# SPEC-0029: Point-in-Time Brazilian Fundamentals, Share Counts, Listing Universe & Index Membership (CVM DFP/ITR/FCA + Manual B3 Portfolio Import)

- **Spec ID:** `SPEC-0029`
- **Status:** `Approved`
- **Execution Wave:** `Wave 6 side lane. The branch is cut from main only after SPEC-0010 (PR #4, implementing its A1 rule) and the SPEC-0025 implementation are merged and the Architect pre-flight PF-1..PF-5 (§2.2) has landed.`
- **Model Routing (Implementer):** `Claude Opus 5.5 (high effort)` *(alternate: `Antigravity Gemini 4 Neon`)*
- **Model Routing (Reviewer):** `Antigravity Gemini 4 Neon (clean context, PR diff)` *(alternate: `Claude Opus 5.5 (high effort)`, clean context, never the implementing session)*. Codex is not used (quota).
- **Depends On (hard):** `SPEC-0002` *(identifier types `Cnpj`, `CvmCode`, `Figi`, `ExchangeMic`; `CorporateActionEvent`; `AssetClass`; `parquet_partition_path`)*, `SPEC-0003` *(storage crate, DuckDB + Parquet, PIT guard rules)*, `SPEC-0004` *(`HttpGateway`, `Clock`, `provider.toml`)*, `SPEC-0010` *(CVM Dados Abertos connector `global::cvm`, merged with its review fixes and its A1 rule, CS-1)*, `SPEC-0025` *(Rosetta core types `RosettaSnapshot`, `TickerAlias`, `InstrumentRecord`, `EntityProfile`, `AliasNamespace`)*, Architect pre-flight `PF-1..PF-5` (§2.2).
- **Consumers (soft, not blocking):** `SPEC-0015` *(dataset read contract §4.3: `fundamentals_pit`, `entity_map`, `index_membership_pit` are "optional — no writer yet")*, `SPEC-0017`, `SPEC-0021`, `SPEC-0022` *(XS-12)*, `SPEC-0024`, `SPEC-0026` *(host scheduling and writer callbacks, CS-3)*, `SPEC-0028` *(vintage vocabulary, CS-9)*.
- **Closes / unblocks:** PersonalBB audit item **P-10** (writers of `fundamentals_pit`, `entity_map`, `index_membership_pit`); unblocks **P-32**, **P-37**, **P-61** (`docs/research/2026-12-07-personalbb-port-audit.md` §3 and step 10).
- **Target Subsystem(s):** `crates/sentinel-core` (new `fundamentals` module: pure domain rules), `crates/sentinel-providers` (new `fundamentals_br` module: CVM side-file parsers, B3 manual-import parser, pure normalization pipeline), `crates/sentinel-storage` (new `fundamentals` module: Parquet writers and PIT readers).
- **Branch / Worktree Convention:** `feat/spec-0029-fundamentals-pit`
- **Architectural References:** `docs/architecture/01-data-architecture-and-sources.md`, `docs/architecture/02-engineering-governance-and-ui.md`, `crates/sentinel-core/AGENTS.md`, `crates/sentinel-providers/AGENTS.md`, `crates/sentinel-storage/AGENTS.md`, `specs/SPEC-0010-global-providers-eodhd-filings.md` (A1), `specs/SPEC-0015-squant-sdk-and-query.md` §4.3–§4.7, `specs/SPEC-0025-entity-resolution-rosetta-stone.md` §4.1.2, §4.1.6, §4.1.11.

> **Pre-flight facts (Architect, 2026-12-07).** First audited against `main` @ `55b48a0` and `origin/feat/spec-0010-global-providers-eodhd-filings` @ `33443ae`. Re-audited in review round 1 against `main` @ `84c7d92` (AGENTS.md D3 time-of-day rule; SPEC-0010 A1) and PR #4 head `568fd82`, then in review round 2 against PR #4 head `f761104`, which contains the A1 code and vectors (C1). PR #4 merged as `32d510d`. The composed E1 test for this Spec remains pre-flight. These facts constrain the design.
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
> **Code and governance facts.**
> - C1. **Binding rule (AGENTS.md D3 and SPEC-0010 A1, `main` @ `84c7d92`).** For CVM `DT_RECEB`, a date-only value maps to the start of `D + 1` in `America/Sao_Paulo`. A `YYYY-MM-DD HH:MM:SS` value is São Paulo wall-clock time, converted with `jiff` (`.later()` on ambiguity), never UTC. An RFC 3339 instant with an explicit offset keeps that instant. A1 fixes the vectors `2024-03-28` → `2024-03-29T03:00:00Z`, `2018-02-10` → `2018-02-11T02:00:00Z` and `2024-03-28 18:30:15` → `2024-03-28T21:30:15Z`. **Implementation gate:** PR #4 head `f761104` implements these branches in `parse_cvm_timestamp` and contains the A1 checks in `cvm_dados_abertos_contract.rs`. The corrected connector merged as `32d510d`. Its composed E1 test remains the branch gate (CS-1). This Spec never edits PR #4; it consumes the corrected connector.
> - C2. The connector's public API is `CvmDadosAbertos::fetch_archive(dataset, year) -> CvmRawArchive { bytes, archive_sha256, .. }`, `parse_statement_zip` (with a filter whose `as_of_date` is optional), `parse_filing_meta_zip`, `CvmStatementRow` (with `known_at`, `delivery_date: Option<Date>`, `version`, `vintage_id`, `fiscal_order`, `currency_scale`, `scaled_value`, `period_start`, `observation_date`) and `CvmFilingMeta`. `vintage_id` has the core type `sentinel_core::VintageId` (validated: non-empty, at most 128 bytes, no whitespace or control characters) and is built by `global::cvm::vintage_id_from_filing(dt_refer, version)` as `{DT_REFER}.v{VERSAO}`. `global::cvm::compare_cvm_vintage_ids` parses that plain form and the bare `v{N}` form, and falls back to lexicographic order for any other id. This Spec never calls it (§4.3.1). `CvmStatementRow.equity_column` is a `String` that is empty when `COLUNA_DF` is absent. `CvmStatementRow` exposes **no** source-precision field. The connector parses **no** `composicao_capital` CSV, **no** FCA `valor_mobiliario` CSV and **no** cadastro file.
> - C3. The connector's module doc states that CVM ZIPs keep only the latest `VERSAO` of each filing (observed behaviour; no CVM page states it, see U2).
> - C4. `TickerAlias` visibility in SPEC-0025 uses a single `as_of` on both axes (`known_at <= as_of` and `valid_from <= as_of`). A historical ticker learned today is therefore invisible to `RosettaIndex::resolve` at a past `as_of` (§4.1.2 there). This Spec reads listing identities from the public `RosettaSnapshot` and keeps identity knowledge on its own axis (§4.1, §4.6.3, CS-2).
> - C5. `sentinel-core` has `jiff` without a tz database; `sentinel-providers` has `jiff` with `tzdb-bundle-always`. Every civil-date → instant conversion in `America/Sao_Paulo` happens in providers.
> - C6. SPEC-0015 §4.3 keys `fundamentals_pit` by `open_data_id`, but SPEC-0025 §4.3.4 keeps every live `OpenDataId` empty until its CS-10. A writer that fills `open_data_id` live would fabricate ids. This Spec writes the column as null and adds an issuer key (§4.1, CS-4).
> - C7. Ledger decisions (2026-12-07): the B3 site is never downloaded automatically by default (manual import is the default path); usage is private and non-commercial for now; FinceptTerminal is clean-room only. No FinceptTerminal code or data informs this Spec.
> - C8. `crates/sentinel-storage/Cargo.toml` declares `parquet` with `default-features = false, features = ["arrow"]`: no compression codec is compiled. The existing writer (`analytical/partitions.rs`, `write_partition`) builds `WriterProperties` with dictionary encoding disabled and no codec, so its files are uncompressed. Every `Cargo.toml` is protected (§2.4).
> - C9. Other Specs already name a `KnownAtBasis` enum with different variants: SPEC-0013 (`FilingAcceptance`, `PublisherDeclared`, `FirstCapture`), the SPEC-0028 draft (`Official`, `Fetch`; its X-02 moves the type into core) and SPEC-0031 (`FirstCapture`). This Spec therefore uses the distinct name `FundamentalsKnownAtBasis` with frozen literals (§4.2, CS-9).
> - C10. `crates/sentinel-providers/src/global/time.rs` (merged with SPEC-0010 A1) is public (`pub mod time` in `global/mod.rs`). It exposes `sao_paulo_tz()`, `wall_clock_in_tz(dt, tz)` (`.later()` on ambiguity) and `date_known_at_in_tz(date, tz)` (start of `D + 1` in `tz`, `.later()`). This Spec **calls** these helpers for every São Paulo conversion and never re-implements them (§4.2).
> - C11. **Connector knowledge-date precedence (merged code, `global/cvm/parser.rs`).** For statement rows and filing-index rows the connector uses `DT_RECEB` when non-empty. When `DT_RECEB` is absent or empty, it falls back to `DT_ENTREGA` (alias `DATA_ENTREGA`) through the same `parse_cvm_timestamp`, so a date-only `DT_ENTREGA` maps to the start of `D + 1` in `America/Sao_Paulo`. The index-CSV lookup is decided per CSV header (`classify_csv_headers`, `needs_meta_lookup`): only a statement CSV whose header has **neither** column, inside a multi-CSV ZIP that holds an index CSV, takes the `known_at` of that index CSV for `(CNPJ, DT_REFER, VERSAO)`. A header that has either column never uses the lookup, so a row whose columns are present but both empty fails. The single-CSV path has no lookup. With no date at all the parse fails with a `ProviderError`; no capture time and no midnight UTC is substituted.
>
> **Unverified items (Architect verifies in PF-5 before `Approved`; the implementer never guesses them).**
> - U1. Exact CSV column literals of `*_composicao_capital_*.csv`, `fca_cia_aberta_valor_mobiliario_*.csv` and the cadastro file `cad_cia_aberta.csv`, and whether share quantities carry an explicit scale column.
> - U2. Whether DFP/ITR ZIPs ever hold more than one `VERSAO` per `(CNPJ_CIA, DT_REFER)`. The design handles both cases (§4.3.3).
> - U3. The account-code/description literals of the frozen metric map (§4.3.2), including `3.99.01.xx` (basic EPS per class).
> - U4. Whether the cadastro file keeps cancelled issuers (`SIT` cancelled, `DT_CANCEL` filled).
> - U5. The layout of the B3 portfolio CSV that a user downloads by hand (header line, `Código;Ação;Tipo;Qtde. Teórica;Part. (%)` columns, `Quantidade Teórica Total` and `Redutor` footer lines). PF-5 also records whether the daily-portfolio page shows the portfolio of day `D` on or before `D` (the basis of `effective_date_next_day`, §4.7.1). If B3 publishes it only after `D`, the implementer stops and the Architect amends §4.7.1 before any `DailyPortfolio` import is accepted (as for U6).
> - U6. Whether `DT_ENTREGA` / `DATA_ENTREGA` is date-only (`AAAA-MM-DD`, no time of day) in every DFP, ITR and FCA CSV that the connector reads (C11).
>
> **Review round 3 (2026-12-07, Architect cross-check; two blocking D3 defects, each confirmed 2-0).**
> - **B1 — silent revisions.** A silent revision (same `(dataset, issuer, DT_REFER, VERSAO)`, new content) used to reuse the connector `vintage_id`, so two publications shared one id and derived rows inherited it. Fixed in §4.3.1 and §4.3.3: each publication gets its own frozen `vintage_id` (`{DT_REFER}.v{VERSAO}+{12 hex}`), a stored `source_vintage_id` keeps the connector id, and `known_at` is the capture time. Derived rows take the max input `known_at` and embed the latest input's stored id (§4.4). Vectors: E2 stores D and E. Acceptance: vintage uniqueness (§7).
> - **B2 — index snapshot `known_at`.** The `effective_date_floor` inference (00:00 São Paulo on the effective date) cited no B3 publication rule. It is removed for every snapshot kind. Without a declared date, `known_at` is the start of `effective_date + 1` in São Paulo. A declared publication date is never ignored and always maps to the start of `declared + 1` (§4.2, §4.7.1). Vectors: E1, E6.
> - **Non-blocking.** Every date-only and wall-clock São Paulo conversion calls `global::time` (C10). `vintage_id` uses `sentinel_core::VintageId`. `entity_map` removals are tombstone rows (`removed = true`), never deletes. The `DT_ENTREGA` fallback is documented (C11, U6, §4.2). Staging files use the `.sentinel-tmp-` prefix (SPEC-0027) before the atomic rename (§4.9).
>
> **Review round 4 (2026-12-07, verifier correction round on round 3; every finding blocking).**
> - **V1/V12 — capture commit.** CVM capture outputs had no commit rule, so rows of a crashed capture stayed visible and a later capture could reuse their `vintage_id` with another `known_at`. Fixed: every row a capture writes carries its capture key, the host writes the `cvm_capture_log` row last as the commit, and readers return a row only when its committed capture-log row is visible (§4.9, §4.10, CS-3).
> - **V2 — unchanged-archive skip.** The skip now compares only with the **most recent** committed capture of the same `(source, year)`, so a return to an earlier archive (A1 → A2 → A1) is classified (§4.10, CS-3, E2 store D).
> - **V3/V7 — first publication after a silent revision.** Case 1 used the connector `known_at` even when the content was first seen much later. Fixed with rule (a): `known_at = max(connector known_at, captured_at, floor + 1 ns)`, basis `capture_time` whenever it differs from the connector instant. The connector instant is kept in `source_known_at` (never a cutoff). Captures of one `(source, year)` are normalized in ascending `captured_at`; an earlier one is rejected (§4.3.3, E2 store B, store F).
> - **V4/V11 — FCA listing rows.** `br_listing_pit` gains `vintage_id?`, `source_vintage_id?`, `silent_revision?` and `source_known_at?` (null for cadastro rows) and is part of the uniqueness test (§4.8, §7).
> - **V5 — superseded versions.** "Highest version known" covers `known_filings` and every filing of the current capture. `PipelineStats` is frozen. A U2 multi-version fixture is added (§4.3.3, §4.10, E2 store G).
> - **V6 — error contract.** `FundamentalsBrError` is frozen. Capture-level failures carry the failed capture-log batch (§4.10).
> - **V8 — snapshot knowledge is frozen across generations.** A later generation that changes a snapshot's kind, dates or `known_at` fails closed (§4.7.3, E6).
> - **V9 — derivation inputs.** `PipelineContext` gains `prior_facts` and `prior_derived`; each capture re-runs the §4.4 derivation over prior and new inputs (§4.10).
> - **V10 — test split.** Uniqueness is asserted in providers on `PipelineOutput.batches` and in storage on hand-built batches. `fundamentals_pit` and `share_counts_pit` gain `dt_refer` (§4.8, §7).
>
> **Review round 5 (2026-12-07, Tech Lead decisions DEC-1..DEC-5 with Architect authority, on five blocking round-2 verifier findings).** Rule (a) and Q7 are unchanged and stay pending the human owner.
> - **DEC-1 — single writer, total order.** One host job normalizes and commits every CVM capture (DFP, ITR, FCA, cadastro) one at a time in ascending `captured_at` across all sources. A context is built only after the previous capture resolved. A failed capture is retried only immediately, with byte-identical content checked against the failed row's `archive_sha256` (`retry_of`, `CaptureRetryMismatch`); with no failed row it is re-fetched as a new capture. The committed capture-log row stores `prev_committed_capture`; `check_capture_commit` fails closed with `CaptureContextStale`. Index generations use their own single-writer queue. The per-`(source, year)` order and the late-retry text are removed. Derived pairs are exactly those simultaneously `LatestKnown` in commit order. One `known_at` tie between derived rows of one key remains possible in commit order (two captures before a shared connector instant); it is ranked by `ingested_at`, which follows commit order, and the §7 fixture now pins it (§4.3.3, §4.4, §4.7.3, §4.10, CS-3, E2 store I).
> - **DEC-2 — `captured_at`.** It is the injected-Clock instant read after `fetch_archive` / `fetch_cadastro` returned the complete body. `fetch_cvm_capture` and `fetch_cadastro` read it; a scripted-transport test pins it (§4.2, §4.10, CS-3, E1).
> - **DEC-3 — E1 index-CSV vector.** The fallback row now uses a multi-CSV ZIP whose statement header has neither column, matching the merged `classify_csv_headers` / `needs_meta_lookup`. Columns present but empty return `Connector` (C11, §4.2, E1, §7).
> - **DEC-4 — two derived classes.** Cross-filing rows (class 1) have null `dataset`, `dt_refer`, `version`, `source_vintage_id` and `source_known_at`, and `silent_revision` = any input's. Same-filing rows (class 2) carry their publication's provenance and a null `derived_from`. `prior_derived`, `DerivedFactRow` and `stats.derived_rows` cover class 1 only (§4.4, §4.8, §7(e)).
> - **DEC-5 — smaller fixes.** (a) A stop-and-amend rule if PF-5 finds the daily portfolio published after `D` (U5, §4.7.1). (b) `.r{k}` uses the smallest `k ≥ 2` whose full id is unused; store D gains a fifth capture (A → B → A → B → A → `+<h1>.r2`). (c) `fundamentals_pit` gains `dataset?`, and the uniqueness test groups it by natural key plus `dataset`. (d) An empty `equity_column` maps to null. (e) A declared publication more than 31 days before the effective date is rejected (`DeclaredPublicationTooEarly`) unless forced; the flag is stored. (f) New basis `capture_floor` for `known_at = floor + 1 ns`; the case rule decides the basis, and `source_precision_unspecified` wins only in case 1 when `known_at = source_known_at`. (g) `normalize_cadastro` obeys the single-writer order. (h) C2 states that `compare_cvm_vintage_ids` also parses `v{N}` and falls back to lexicographic order; this Spec never calls it.
> - **Uniqueness scope (final fix).** The §7 vintage uniqueness test runs on each history separately: per store of E2–E5 and E7, and within stores H and I per variant or commit order. Different stores and variants are alternative histories of the same series, so pooling them would give one `vintage_id` two `known_at` values or two contents (for example store A vs store B, or store H's later-capture vs retry variants). The round-3 counter-example stays the negative case (§7, E2 store I).

---

## 1. Goal

Sentinel has no writer for point-in-time fundamentals, share counts, the Brazilian listing universe or index membership, so every consumer that needs them (SPEC-0015 field catalog and universes, SPEC-0017 factor research, SPEC-0021/0022 index views, SPEC-0024 risk models) fails closed with `DatasetUnavailable`. This Spec delivers, as library code plus offline tests, the pure domain rules (`sentinel-core::fundamentals`), the CVM side-file parsers and the manual B3 portfolio import (`sentinel-providers::fundamentals_br`), and the Parquet writers and PIT readers (`sentinel-storage::fundamentals`) for ten datasets: raw CVM account facts, canonical fundamentals, share counts, a CVM filing index, a CVM capture log, `entity_map`, the Brazilian listing universe, index snapshots, snapshot members, and index membership intervals. When complete, a synthetic store answers "what was known on `as_of`" for every dataset, and every answer (values, outcomes, completeness verdicts and labels) is unchanged after every row known after `as_of` is deleted. Absent history is reported as `NotVisible` with its capture coverage instead of a number, every heuristic output is marked `approx`, and Arrow batches carry a column superset of the SPEC-0015 §4.3 contract. No CVM value is visible before Sentinel's first capture of the archive that holds it, because its `known_at` is never earlier than that capture (§4.3.3). This Spec therefore does **not** reconstruct history before the first capture (R-A, R-K, FP-10).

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
| **PF-4** | `docs/ledger.json` | Add SPEC-0029 (status `drafting`), reserve the ten dataset names of §4.8, record CS-1..CS-9 and the open risks of §4.13. | Ledger is Architect-owned. |
| **PF-5** | this Spec | Verify U1–U6 against the official dictionaries (`meta_*_txt.zip` on each dataset page) and one hand-downloaded B3 portfolio file. Replace every *(PF-5)* marker in §4.3.2, §4.5.1, §4.6.1, §4.7.2 with the verified literal. Confirm on `main` that the merged connector passes the CS-1 vectors (§4.11 E1) and still exposes no source-precision field (C2); if it exposes one, amend §4.2 and E1 to use it. Then move the Spec to `Approved`. No real data enters the repository. | Column literals and the upstream contract must be verified, never guessed. |

If PF-1..PF-3 are not on `main` at branch time, the implementer stops and asks the Architect. There is **no** implementer fallback hunk.

### 2.3 Explicitly Reserved (owned by other Specs; DO NOT CREATE OR MODIFY)
- `crates/sentinel-providers/src/global/**` (`SPEC-0010`), including `global/cvm/**` and its date helpers (A1 keeps them inside `global/**`); this Spec only **calls** its public API.
- `crates/sentinel-providers/src/rosetta/**`, `crates/sentinel-core/src/rosetta/**`, `crates/sentinel-storage/src/state/rosetta.rs` (`SPEC-0025`); this Spec only **reads** `RosettaSnapshot` values.
- `crates/sentinel-providers/src/official/**` (including SPEC-0028's `official/common.rs` and any shared `date_known_at` helper), `src/vintage/**`, `src/brapi/**`, `src/http/**`, `src/manifest.rs`, `src/registry/**`, `src/rate_limit/**`, `src/error.rs`, `src/stream/**` (`SPEC-0004`/`SPEC-0007`/`SPEC-0028`).
- `crates/sentinel-storage/src/analytical/**`, `src/state/**`, `src/pit_guard.rs`, `migrations/**` (`SPEC-0003` and its amendments). This Spec adds **no** SQLite migration.
- `crates/sentinel-host/**` (`SPEC-0026`), `crates/sentinel-squant/**`, `python/**` (`SPEC-0009`, `SPEC-0015`–`SPEC-0018`), `apps/desktop/**`.
- **Sibling packages (disjoint by construction):** Brazilian rates/fixed income, official economic calendars, and news. This Spec adds no module under `official/`, no calendar type, no DataHub topic, no news type, and it never computes business days: every effective date comes from a source file (§4.7).

### 2.4 Protected / Read-Only Paths
- `/AGENTS.md`, `/CLAUDE.md`, `crates/*/AGENTS.md`, `apps/*/AGENTS.md`
- Every `Cargo.toml`, `Cargo.lock`, `deny.toml`, `rust-toolchain.toml` *(zero new dependencies and zero new features, including Parquet codec features; `git diff` on them MUST be empty)*
- `crates/sentinel-core/src/lib.rs`, `crates/sentinel-providers/src/lib.rs`, `crates/sentinel-providers/build.rs`, `crates/sentinel-storage/src/lib.rs` *(after PF-1..PF-3)*
- Every existing file of `crates/sentinel-core/src/*.rs`, `benches/**` of every crate
- `tools/**`, `.github/**`, `docs/**`, `specs/**`, `.sentinel/**` *(except `.sentinel/handoff.json`)*

> **Worktree, Branch & PR Hygiene:** create the worktree on `feat/spec-0029-fundamentals-pit` from an up-to-date `main` that contains SPEC-0010 (with A1 implemented), SPEC-0025 and PF-1..PF-3. Open a **draft PR** with the first commit; commit and push often; never commit `docs/progress.*` or `Cargo.lock`; never run repo-wide formatters; never use `[skip ci]`.

---

## 3. Out of Scope

- **Running the pipeline in production:** scheduling, the weekly capture job, opening the gateway, calling Rosetta, calling the writers, `DataReady` events, the manual-import intake from the desktop. All of it is a SPEC-0026 amendment (CS-3). This Spec ships library code and test-only wiring.
- **Editing** `global/cvm/**` (including PR #4), Rosetta code, the resolver, or any shared registration file (§2.2, §2.3).
- **Any read whose knowledge cutoff is later than `as_of`.** In particular, valid-time reconstruction of the listing universe (rows learned after `as_of` admitted because their valid interval covers the date) and retrospective identity attribution (a FIGI attributed before its `identity_known_at`). Both would breach `crates/sentinel-storage/AGENTS.md` §5 explicitly. They are not in this MVP and are forwarded to a separate Spec (FP-10, §4.13).
- **Automatic download of anything from the B3 site** (P-04, ledger C7). B3 portfolio files enter only through `b3_portfolio::parse` on bytes the host read from a user-chosen local file.
- **Regulatory free float** ("ações em circulação" in the CVM sense, which excludes controlling-group, management and treasury holdings) and every FRE dataset. This Spec's `outstanding_ex_treasury` is **not** free float and is never labelled with that term (future port FP-1, §4.13).
- **IPE-derived corporate events** (P-10 `cvm_events`), split derivation from CVM/B3 notices, FX conversion of non-BRL statements, valuation (P-37), factor screens (P-32), breadth/pairs (P-61), any UI, IPC command, MCP tool or DataHub topic.
- **Metric maps for financial-institution or insurer statement plans.** Their raw account facts are stored; no canonical metric is derived from them in v1 (§4.3.2).
- **SEC EDGAR fundamentals.** The schemas are issuer-scheme-generic (§4.1) so a later Spec can add `sec_cik` rows without a migration, but no US writer ships here (EDGAR's zone `America/New_York` is that Spec's concern).
- **Committing real data:** no CVM row, no B3 portfolio, no real ticker, CNPJ or FIGI appears in fixtures (§4.11).

---

## 4. Contracts & Types

All production code obeys S2 (no `.unwrap()`, `.expect()`, `println!`, `dbg!`, no lock across `.await`; every DuckDB/Parquet call inside `spawn_blocking`) and S5 (log fields are dataset ids, years, counts, durations and SHA-256 prefixes, never company names). New error types: `FundamentalsError` (core, `thiserror`), `FundamentalsBrError` (providers), and existing `StorageError` variants (storage). `ProviderError`, `CoreError` and `StorageError` are not modified.

**PIT invariant (applies to every reader and every core function in this Spec).** For any `as_of`, the complete output (values, `NotVisible` outcomes, coverage labels, completeness verdicts and reasons, `stale`/`approx` flags, continuity labels, unresolved counts) is a function of the rows whose `known_at <= as_of` and, where present, whose `identity_known_at <= as_of` (or is null). For capture-committed datasets (§4.8) a row also needs its committed `cvm_capture_log` row, whose `known_at = captured_at`, to be visible at `as_of` (§4.9). Deleting every other row from every dataset changes nothing. Every pure core function that takes `as_of` returns `Err(FundamentalsError::FutureRowInInput)` if any input row violates this, so a reader bug cannot leak through core.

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

- **Issuer-level rows** (account facts, fundamentals, share counts, filing index) are keyed by `(issuer_scheme, issuer_id)`. A CNPJ is an official registry identifier validated by the frozen `Cnpj::parse` (check digits, alphanumeric CNPJ of IN RFB 2.229/2024 accepted). It is not a vendor ticker. Issuer-level rows carry no instrument attribution.
- **Instrument-level rows** (`br_listing_pit` security rows, snapshot members, membership intervals) attribute a canonical `Figi`. A raw exchange ticker is an **attribute** (`ticker` column), never the sole key. A row whose FIGI cannot be resolved deterministically is written with `figi = NULL` and `resolution_state = 'unresolved'`; readers exclude such rows unless asked and count them in the completeness verdict.
- `open_data_id` and `lei` columns exist for SPEC-0015 compatibility. Writers fill them **only** from Rosetta versions visible at the row's `known_at`; `open_data_id` is therefore always null live until SPEC-0025 CS-10 (C6). No writer derives an id from a name.
- **Identity has its own knowledge time.** A source fact's `known_at` is the source's knowledge time. The attribution "ticker *T* on date *d* is FIGI *X*" has a separate knowledge time, `identity_known_at`: the instant from which Rosetta's knowledge (alias versions with `known_at <= t` and not superseded at `t`) yields *X* for *(T, d)*. Ingestion computes the full identity history of each ticker-date with everything Rosetta knows at `ingested_at` (§4.6.3) and writes **one row per identity state** (append-only). A Strict read (the only read mode of this Spec) shows an attribution only when `identity_known_at <= as_of`; before that the same fact is shown as unresolved. Consequences:
  - **No revealing:** an identity learned after `as_of` never resolves a member, completes a snapshot, or changes a continuity label at `as_of`.
  - **No hiding:** re-running ingestion with more Rosetta knowledge never removes an attribution that was knowable at an earlier `as_of`. The earlier identity state is rewritten with its original `identity_known_at`, because the history is recomputed from all alias versions, not from the latest one.
  - **Corrections:** if Rosetta later maps *(T, d)* to a different FIGI *Y*, the history holds *X* from `t1` and *Y* from `t2`. A Strict read at `as_of ∈ [t1, t2)` returns *X*, as believed then.

### 4.2 Knowledge time (Rule D3)

```rust
// sentinel_core::fundamentals::known_at
#[non_exhaustive]
pub enum FundamentalsKnownAtBasis {
    SourceDateNextDay,          // official date-only field → start of the next civil day in the source's zone (CVM: America/Sao_Paulo)
    SourceInstant,              // official instant: explicit offset kept, or source wall clock converted per AGENTS.md D3
    SourcePrecisionUnspecified, // instant passed through from the SPEC-0010 connector, which applies A1 but does not say which branch applied
    CaptureTime,                // no usable source date (cadastro, capture log), a silent revision, or a CVM publication first captured after
                                // its connector instant (§4.3.3 rule (a)): the capture instant from the injected Clock, read after the
                                // complete body was received (captured_at, below)
    CaptureFloor,               // a CVM publication whose known_at is floor + 1 ns (§4.3.3): 1 ns after an earlier publication of the
                                // same (dataset, issuer, dt_refer), later than its captured_at (and, in case 1, its connector instant)
    EffectiveDateNextDay,       // inferred upper bound: start of effective_date + 1 in America/Sao_Paulo (B3 portfolio, no publication declared)
    UserDeclaredPublication,    // a user-declared publication date d (before or after the effective date; d < effective_date − 31 days only
                                // when forced, §4.7.1): start of d + 1 in America/Sao_Paulo; approx
}
impl FundamentalsKnownAtBasis {
    pub fn as_str(self) -> &'static str;                 // the frozen literal below
    pub fn parse(s: &str) -> Option<Self>;               // exact inverse of as_str
    pub fn spec0028_projection(self) -> Option<&'static str>; // frozen column below; None = no projection
}
```

**Frozen literals** (the `known_at_basis` column of every dataset of this Spec uses exactly these strings; changing them needs an amendment):

| Variant | `known_at_basis` literal | Kind | SPEC-0028 `KnownAtBasis` projection |
|---|---|---|---|
| `SourceDateNextDay` | `source_date_next_day` | official field, conservative date rule | `official` |
| `SourceInstant` | `source_instant` | official field, exact instant | `official` |
| `SourcePrecisionUnspecified` | `source_precision_unspecified` | official field converted by the A1 connector; only the branch label is missing | `official` |
| `CaptureTime` | `capture_time` | Sentinel's own capture instant | `fetch` |
| `CaptureFloor` | `capture_floor` | Sentinel's capture bound moved 1 ns past an earlier publication (monotonicity) | `fetch` |
| `EffectiveDateNextDay` | `effective_date_next_day` | **inference** (a conservative upper bound, not a publication observation) | none |
| `UserDeclaredPublication` | `user_declared_publication` | **user claim** (not an official observation) | none |

An inferred or user-declared basis is never projected to `official`, even though doing so would simplify consumers. Rows with no projection are never exposed as SPEC-0028 vintages (CS-9).

- **Connector contract (C1, CS-1).** Pass the connector `known_at` through unchanged from `CvmStatementRow` and `CvmFilingMeta` into `source_known_at`. The stored `known_at` of a CVM row is then fixed by the classification of §4.3.3: it equals the connector instant only when Sentinel captured the content no later than that instant, and is otherwise later (rule (a), basis `capture_time` or `capture_floor`). `source_known_at` is an audit column: no reader, SQL predicate or core function uses it as a knowledge cutoff. Because the connector exposes no source precision (C2), a case-1 CVM row (§4.3.3) whose `known_at` equals its connector instant gets `source_precision_unspecified`. The case rule of §4.3.3 decides the basis, and it wins over this sentence: a case-3 row never gets `source_precision_unspecified`, even when its `captured_at` equals the new connector instant. `SourceDateNextDay` and `SourceInstant` are used only if PF-5 finds an explicit precision field on the merged connector; this Spec never infers the branch from the UTC time of day (a true `00:00:00Z` instant exists).
- **`DT_RECEB` missing: the `DT_ENTREGA` fallback (C11).** This Spec never parses `DT_RECEB` or `DT_ENTREGA` itself; every CVM filing `known_at` comes from the connector. When `DT_RECEB` is absent or empty, the connector uses `DT_ENTREGA` / `DATA_ENTREGA`. That fallback must be **date-only**: `D` maps to the start of `D + 1` in `America/Sao_Paulo` (`date_known_at_in_tz(D, sao_paulo_tz())`), basis `source_precision_unspecified` like every connector row. A statement CSV whose header has neither column, in a multi-CSV ZIP, takes the archive index CSV's `known_at` for `(CNPJ, DT_REFER, VERSAO)`. A row whose columns are present but both empty is an error, like a row with no date (C11). If no date exists at all, the connector's parse error is returned as `FundamentalsBrError::Connector` for that archive, carrying the archive's failed `cvm_capture_log` batch (`outcome = 'failed'`, §4.10), and nothing else from the archive is written. No row ever gets capture time or midnight UTC as a substitute for a missing filing date. If PF-5 finds a time of day in any `DT_ENTREGA` (U6), the implementer stops and the Architect amends CS-1 (a SPEC-0010 change); this Spec never re-derives `known_at` from `DT_ENTREGA`. E1 pins the fallback vectors.
- **Local rule for B3 imports (`fundamentals_br::known_at`).** `next_day_start_sp(d)` is a one-line wrapper that **calls** `global::time::date_known_at_in_tz(d, global::time::sao_paulo_tz()?)` (C10). It returns the first representable instant of civil day `d + 1` in `America/Sao_Paulo` (`.later()`), which exists even when 00:00 is skipped by a DST change. The valid-time instant `valid_at` of §4.6.3 (00:00 São Paulo of a civil date) is likewise `global::time::wall_clock_in_tz(d.at(0, 0, 0, 0), sao_paulo_tz()?)`. Nothing under `fundamentals_br/**` calls `TimeZone::get`, `to_ambiguous_zoned` or `to_zoned` (§6 `TZ_HELPERS_REUSED_OK`). These wrappers serve only §4.6.3 and §4.7; they never touch CVM rows. When SPEC-0028 M2 publishes the shared `date_known_at(date, tz)`, an amendment points the wrapper at it (CS-9).
- **Silent revisions and late first captures** (§4.3.3) use `capture_time`: `known_at` is the capture instant, never the original filing's `known_at`. When monotonicity moves `known_at` to `floor + 1 ns`, the basis is `capture_floor` instead.
- **`captured_at` (frozen).** A capture's `captured_at` is the injected-Clock instant read **after** `CvmDadosAbertos::fetch_archive` (or `fetch_cadastro`) has returned the complete body. It is never read at job start or before the request, so rate limiting, retries or a slow download can only make it later than the moment the content was received, never earlier. `fetch_cvm_capture` and `fetch_cadastro` (§4.10) read the clock this way and return the value; the host uses no other source for `captured_at`. Every "no look-ahead" argument of §4.3.3 rests on this rule.
- **`ingested_at`** (system time) is written on every row from the injected clock and never used as knowledge time. Readers may filter `ingested_at <= ingested_before` to reproduce an earlier run.
- Every row carries `known_at` (`Timestamp(ns, "UTC")`, non-null) and `known_at_basis` (utf8, a frozen literal).

### 4.3 Statement facts, metric map, versions and visibility

#### 4.3.1 Facts

```rust
// sentinel_core::fundamentals::{metric, version}
pub enum Consolidation { Consolidated, Individual }
pub enum FactSource { OwnFiling, Comparative }   // ORDEM_EXERC: ÚLTIMO → OwnFiling; PENÚLTIMO → Comparative
pub struct FilingRef {
    pub dataset: CvmFilingKind,                  // Dfp | Itr | Fca
    pub issuer: IssuerRef, pub dt_refer: jiff::civil::Date, pub version: u32,
    pub vintage_id: sentinel_core::VintageId,    // stored id of this publication (§4.3.3): the connector id for the first
                                                 // publication, "{DT_REFER}.v{VERSAO}+{12 hex}[.r{k}]" for a silent revision
    pub source_vintage_id: sentinel_core::VintageId, // connector value per SPEC-0010 A1: "{DT_REFER}.v{VERSAO}", always plain
    pub silent_revision: bool,
    pub known_at: Timestamp, pub known_at_basis: FundamentalsKnownAtBasis, // stored values, fixed by §4.3.3
    pub source_known_at: Timestamp,              // connector instant (DT_RECEB / DT_ENTREGA / index CSV, C11); audit only
    pub capture: CaptureKey,                     // the capture that wrote this publication (commit key, §4.9)
    pub archive_sha256: [u8; 32], pub filing_content_sha256: [u8; 32], // per-filing content hash (§4.3.3)
}
pub struct CaptureKey { pub source: CaptureSource, pub year: Option<i32>, pub captured_at: Timestamp, pub ingested_at: Timestamp }
pub struct AccountFact {
    pub filing: FilingRef, pub source: FactSource, pub consolidation: Consolidation,
    pub statement: StatementCode,                // Bpa | Bpp | Dre | Dra | DfcMd | DfcMi | Dmpl | Dva
    pub account_code: String, pub account_name: String, pub fixed_account: Option<bool>,
    pub period: PeriodSpan,                      // { start: Option<Date>, end: Date }
    pub value: f64,                              // currency units after ESCALA_MOEDA (CvmStatementRow.scaled_value)
    pub currency: String,                        // MOEDA, verbatim (e.g. "REAL")
    pub equity_column: Option<String>,           // DMPL COLUNA_DF, verbatim; None when the connector's String is empty
                                                 // after trimming whitespace (every non-DMPL statement)
}
```

`AccountFact` is built from `CvmStatementRow` by `fundamentals_br::cvm_statements::to_account_fact` (pure), which preserves the connector `known_at` unchanged in `source_known_at` (§4.2); the classification of §4.3.3 then sets the stored `known_at`. Every DFP/ITR line, fixed or not, is kept in `fundamentals_accounts_pit` (the audit trail of the account map). `to_account_fact` maps an empty `CvmStatementRow.equity_column` (after trimming whitespace, as the connector does) to `None` (null in every dataset), so the row dedup key and the DMPL test never depend on how an empty string is read. `vintage_id` values are identifiers, never compared lexicographically and never passed to `compare_cvm_vintage_ids` (which does not parse the silent-revision suffix and falls back to lexicographic order for it, C2); ordering always uses the frozen `order_by` of §4.8. Every `vintage_id` and `source_vintage_id` in this Spec has the type `sentinel_core::VintageId` (never a raw `String`); building one that fails `VintageId::new` is a typed error, never a truncation.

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

- `total_debt = debt_current + debt_noncurrent` is derived (`quality = 'derived'`, a same-filing derived row, class 2 of §4.4) only when both come from the same publication (same stored `vintage_id`).
- `ebitda` and `capex` are **not** mapped: their CVM lines are not fixed accounts. SPEC-0015 fields over them return null with `_quality = 'not_available'` (CS-4).
- The table is frozen. Changing it needs a Spec amendment. A PF-5 mismatch makes the implementer stop and ask the Architect, never edit the table to fit.

#### 4.3.3 Version store, capture coverage and PIT selection (`version.rs`)

**Write rule (append-only, D3).** A row is never mutated or deleted. A **filing key** is `(dataset, issuer, dt_refer, version)`. A **publication** is one content of a filing key, seen first at one knowledge instant. Every publication has exactly one `vintage_id`, and no two publications of a filing key share one (rule D3: `vintage_id` is unique per publication within a series).

- **`filing_content_sha256`** (frozen). For each source row of the filing in the archive, compute `SHA-256(tag ‖ enc)`, where `enc` is the §4.9 frozen row encoding of the row's content columns and `tag` is one byte: `0x01` statement row (`statement`, `consolidation`, `account_code`, `account_name`, `fixed_account`, `period_start`, `period_end`, `source`, `value`, `currency`, `equity_column`), `0x02` composição-do-capital row (`share_class`, `kind`, `reference_date`, `raw_value`), `0x03` FCA `valor_mobiliario` row (its parsed listing columns, §4.6.1). Sort these digests ascending bytewise, concatenate them, and hash the result. The hash excludes every knowledge, ingestion and archive field (`known_at`, `ingested_at`, `archive_sha256`), so a re-zipped archive with unchanged content changes nothing.
- **Single writer, total order (frozen).** One host job normalizes and commits **all** CVM captures (every DFP, ITR and FCA year archive and every cadastro capture), strictly one at a time, in ascending `captured_at` across **all** archives and sources. A capture's `PipelineContext` is built only after the previous capture has resolved. A capture resolves either as committed or as failed and abandoned. Retries follow §4.10: only immediately, before any other capture is normalized, and only with byte-identical archive content. Once a later capture has started, an earlier failed capture is never retried. Two checks enforce the order in the library:
  - *Normalize time.* `normalize_cvm_capture` and `normalize_cadastro` reject a capture whose `captured_at` is not strictly later than the latest committed capture of **any** source in `ctx.known_archives`, or whose `ctx.ingested_at` is not strictly later than that capture's `ingested_at`, with `FundamentalsBrError::CaptureOutOfOrder`, and emit nothing (no capture-log row). A retry of a failed capture is not out of order, because its committed row was never written.
  - *Commit time.* The committed capture-log row stores `prev_committed_capture`, the capture key of the latest committed capture that the context was built on (null for the first CVM capture ever). Right before writing that row, the host re-reads the latest committed capture and calls `check_capture_commit` (§4.10). On a mismatch it fails closed with `FundamentalsBrError::CaptureContextStale` and writes no commit row.

  This total order removes every cross-archive interleaving. Commit order equals ascending `captured_at`, and `ingested_at` also increases in commit order. Each capture is classified against every earlier committed capture and against nothing later. So the §4.4 derived pairs are exactly the pairs that were simultaneously `LatestKnown` in commit order, and no retry can add a pair or reorder `known_at` after a later capture. A retry can no longer create a `known_at` tie between derived rows of one key; the one tie that commit order still allows is ranked by commit order (§4.4).
- **Classification.** Within one capture, filings are processed in ascending `(dataset, issuer, dt_refer, version)`. The **known set** `K` is `ctx.known_filings` (committed rows only, §4.10) plus the publications already classified earlier in this capture. For each filing:
  - the **current publication** of its filing key is the first row of `K` for that key under the `cvm_filing_index_pit` frozen order;
  - the **floor** is the maximum `known_at` over the fact-writing publications (cases 1 and 3, never case 4) in `K` of the same `(dataset, issuer, dt_refer)`, any version; with none, no floor applies;
  - the **highest version** `vmax` of `(dataset, issuer, dt_refer)` is the maximum `version` over `K` **and every filing of the current capture**, so a lower version is superseded even when the higher one arrives in the same archive.

  The pipeline compares the filing's `filing_content_sha256` with the current publication:
  1. **First publication** (no publication in `K` for the filing key) with `version = vmax`. `vintage_id = source_vintage_id` = the connector id (for example `2023-12-31.v2`); `silent_revision = false`. **Rule (a), frozen:** `known_at = max(source_known_at, captured_at, floor + 1 ns)`. The basis is chosen in this order, first match wins: the connector's (`source_precision_unspecified`, §4.2) when `known_at = source_known_at`, even if that instant also equals `captured_at` or `floor + 1 ns`; else `capture_time` when `known_at = captured_at`; else `capture_floor` (`known_at = floor + 1 ns`). Reason: CVM can change a filing without bumping `VERSAO` (case 3), so the content Sentinel sees at `captured_at` is not proven public at `DT_RECEB`. A first capture is an allowed upper bound (D3); the connector instant alone is not. A capture made before the connector instant (the evening of the `DT_RECEB` day, store E) keeps the connector instant.
  2. **Unchanged** (same hash as the current publication). Nothing is written for the filing.
  3. **Silent revision** (a different hash: CVM changed the filing without bumping `VERSAO`) with `version = vmax`. A new publication with:
     - `source_vintage_id` = the connector id, unchanged;
     - `vintage_id = "{source_vintage_id}+{h}"`, where `h` is the first 12 lowercase hex characters of the new `filing_content_sha256` (for example `2023-12-31.v2+3f9a0c27b1d4`). If another publication of the same filing key in `K` already uses that id (the content went back to an earlier silent revision, A → B → A → B), append `.r{k}` with the smallest integer `k ≥ 2` such that the full id `{source_vintage_id}+{h}.r{k}` is used by no publication of the filing key in `K` (`2023-12-31.v2+3f9a0c27b1d4.r2`). Only the full id counts: a `.r2` under another `h` does not block `.r2` here (A → B → A → B → A gives `+{h(A)}.r2`, E2 store D). If the id with this `h` belongs to a publication with a **different** full hash (a 48-bit prefix collision), the capture fails closed with `FundamentalsBrError::VintageIdCollision`, which carries the failed capture-log batch, and nothing else is written. A return to the first content (A → B → A) is also case 3: it gets `"{id}+{h(A)}"`, never the plain id again;
     - `known_at = max(captured_at, floor + 1 ns)`, `silent_revision = true`, basis `capture_time` when `known_at = captured_at` and `capture_floor` otherwise (never `source_precision_unspecified`, §4.2). `captured_at` is the capture that first shows the new content, an allowed upper bound (D3: first capture), and **never** the original filing's `known_at`. The floor term applies only when an earlier publication's `known_at` lies after this capture (a same-day capture of a date-only `DT_RECEB`, store E).
  4. **Superseded version.** A filing that would be case 1 or case 3 but has `version < vmax` (possible only if U2 finds multi-version archives). Only its `cvm_filing_index_pit` row is written, with the ids, `known_at`, basis and `silent_revision` that case 1 or case 3 would give it. No fact, `fundamentals_pit`, share-count or listing row is written, because the publication would otherwise rank above the newer version under `known_at DESC`. A case-4 row never raises the floor. `PipelineStats.superseded_version_revisions` counts the case-3 shape and `PipelineStats.superseded_first_publications` the case-1 shape (§4.10).

  The floor keeps the fact-writing publications of one `(dataset, issuer, dt_refer)` strictly increasing in `known_at` across versions and silent revisions, so `known_at DESC` always ranks the newest fact-writing publication first. Every case takes `captured_at` as a term of its `max` (`source_known_at` and the floor can only move `known_at` later), so no rule ever sets `known_at` earlier than the capture that first showed the content.
- **Propagation.** Every row of one publication (account facts, `fundamentals_pit` own rows and same-filing derived rows (class 2, §4.4), share counts, FCA `br_listing_pit` rows and its `cvm_filing_index_pit` row) carries the same `vintage_id`, `source_vintage_id`, `known_at`, `known_at_basis`, `silent_revision`, `source_known_at` and capture key (`capture_source`, `capture_year`, `captured_at`, `ingested_at`). All of these are columns of each of those datasets (§4.8). Cross-filing derived rows (class 1) follow §4.4.
- **Row dedup inside one publication.** Fact rows are deduplicated by `(issuer, dataset, dt_refer, vintage_id, statement, consolidation, account_code, equity_column, period, source)`. `equity_column` is part of the key because one DMPL account line repeats once per equity column (`COLUNA_DF`) with the same code and period; a null `equity_column` (every non-DMPL statement, and every empty connector value, §4.3.1) compares equal to null.

**Capture log and capture commit.** Every capture of a CVM archive (DFP, ITR or FCA year ZIP, or the cadastro file) appends one `cvm_capture_log` row `(source, year, archive_sha256, captured_at, outcome, prev_committed_capture, known_at = captured_at, known_at_basis = 'capture_time', ingested_at)`, including captures whose archive is unchanged. `outcome` is `committed` for a capture whose output the host writes in full, and `failed` for a capture that returned a capture-level error or whose write failed (§4.10); a failed row commits nothing. `prev_committed_capture` (four columns, §4.8) is set on committed rows only. The committed row is written **last**, after every other batch of the capture, and publishing it is the capture's commit: a row of a capture-committed dataset is visible only while a `committed` capture-log row with the same capture key `(source, year, captured_at, ingested_at)` is visible (§4.9). The log records only when Sentinel observed an archive. It holds no issuer data, so it reveals nothing about any issuer. Coverage (`Captured`), `known_archives` and the commit join use `committed` rows only.

```rust
pub enum VersionMode { LatestKnown /* default; SPEC-0015 "latest vintage per period filed by then" */, FirstReported }
pub struct ArchiveCapture { pub source: CaptureSource, pub year: Option<i32>, pub captured_at: Timestamp } // committed rows only
pub enum CaptureSource { CvmDfp, CvmItr, CvmFca, CvmCadastro }
pub enum Coverage {
    PreCapture,   // no committed capture of the archive that holds the period's own filing has captured_at <= as_of
    Captured,     // at least one such capture is known at as_of, and no row of the period is visible
}
pub enum PitOutcome<T> {
    Value { value: T, vintage_id: VintageId, known_at: Timestamp, source: FactSource },
    NotVisible { coverage: Coverage },
}
pub fn select_pit(facts: &[AccountFact], captures: &[ArchiveCapture], key: &FactKey,
                  as_of: Timestamp, mode: VersionMode) -> Result<PitOutcome<f64>, FundamentalsError>;
```

Selection for one `(issuer, metric or account, period, consolidation)` at `as_of`. All inputs have `known_at <= as_of`; otherwise the call returns `Err(FutureRowInInput)`.
1. **Candidates** = the visible facts: own filings of that period **and** comparative rows of later filings, which restate it.
2. **No candidate:** `NotVisible { coverage }`. The coverage is `Captured` iff a visible `committed` `cvm_capture_log` row exists for the archive `(dataset of the period's own filing, year(dt_refer))`. Otherwise it is `PreCapture`. Neither label claims that a filing did or did not exist. Making that claim would need rows known after `as_of`, so the PIT result never makes it.
3. **Candidates exist:** `LatestKnown` picks the first row under the dataset's frozen total order (§4.8: `known_at` desc, own filing before comparative, `version` desc, `ingested_at` desc, `row_sha256` asc). `FirstReported` picks the own filing with the minimum `known_at`, with ties broken by the same order. If only comparatives are visible, it falls back to the `LatestKnown` choice.
4. This rule is the **only** source of PIT values for fundamentals. Storage applies `known_at <= as_of` in SQL (§4.9); core applies steps 2–3 on the returned batches. `FirstReported` reads with `latest_per_key = false`.

**Restatement policy and pre-capture history, stated plainly.** Under rule (a) every CVM row has `known_at` at or after the `captured_at` of the capture that first showed its content, and the commit join (§4.9) adds the same bound. So no value from an archive is visible at any `as_of` before Sentinel's first committed capture of that archive; the outcome there is `NotVisible { PreCapture }`. This holds even for a silent revision made before the first capture, which Sentinel cannot detect (store F): the content is stamped when Sentinel first saw it, never at the connector's `DT_RECEB`. If the archive keeps only the latest version (C3), a version dropped before Sentinel captured it is never reconstructed, and the later version is never shown earlier than its own capture. The connector instant is kept in `source_known_at` for audit and for a future reconstruction (FP-10), which needs the human owner's explicit D3 exception (Q7). In steady state, with weekly captures (CS-3; F1 says the archives update weekly), a new filing becomes visible at the first capture that shows it, up to a week after its `DT_RECEB` (R-I). **Bias disclosure:** this is free of look-ahead but not free of bias. A backtest over the window before the first capture has no CVM fundamentals at all, and later data lags CVM by up to one capture interval. The handoff reports this as R-A and R-K. No component of this Spec claims a bias-free reconstruction.

### 4.4 Periods, fourth quarter and trailing twelve months (`period.rs`)

```rust
pub enum FiscalPeriod { Fy, Q1, Q2, Q3, Q4 }
pub enum PeriodKind { Discrete, Ytd, Fy }       // stock metrics: Discrete at period end
pub fn classify(span: PeriodSpan, fiscal_year_start: Date) -> Option<(FiscalPeriod, PeriodKind, i32 /* fiscal_year */)>;
pub fn derive_discrete_quarters(facts: &[SelectedFact]) -> Vec<DerivedFact>;   // flow metrics only; own filings only
pub enum TtmQuality { Quarters, FyFallback }
pub struct TtmValue {
    pub value: f64, pub quality: TtmQuality,
    pub last_period_end: Date,                   // end of the latest quarter (Quarters) or of the FY (FyFallback)
    pub stale: bool,                             // (UTC civil date of as_of − last_period_end) > 200 days (Q4)
    pub components: Vec<VintageId>,              // stored vintage_id of every summed quarter, or of the FY
}
pub fn ttm_at(issuer: &IssuerId, metric: Metric, as_of: Timestamp, facts: &[SelectedFact],
              captures: &[ArchiveCapture]) -> Result<PitOutcome<TtmValue>, FundamentalsError>;
```

- **Classification:** months between `period.start` and `period.end` (inclusive end): 3 → `Discrete`; 6 or 9 → `Ytd`; 12 → `Fy`. The quarter number is `months from fiscal-year start to period end / 3`. The fiscal-year start comes from the DFP `DT_INI_EXERC`, so non-December fiscal years work. Any other span is stored as an account fact and gets no canonical period.
- **Discrete quarters:** ITR DRE gives 3-month rows (used directly). ITR DFC gives YTD only: `Q(n) = YTD(n) − YTD(n−1)`. Q4 is never filed: `Q4 = FY(DFP) − YTD9M(ITR Q3)`. A missing input means no derived quarter (never a guess).
- **Inputs are own filings only.** Comparative (`PENÚLTIMO`) rows never feed a derived quarter, a Q4 or a TTM. They answer only direct queries for the restated period (E2).
- **Two derived classes (frozen; §4.8 and §7(e) use the same definitions).** Every row with `quality = 'derived'` is in exactly one class.
  1. **Cross-filing derived rows** (derived quarters and Q4, whose inputs come from two filings). `derived_from` is non-null and `vintage_id = derived(<derived_from>)`. `dataset`, `dt_refer`, `version`, `source_vintage_id` and `source_known_at` are null. `silent_revision` is true iff any input has `silent_revision = true`. `known_at`, basis and capture key follow the rules below.
  2. **Same-filing derived rows** (`total_debt`, `OutstandingExTreasury`, the `shares_outstanding` projection), whose inputs all come from one publication. They carry that publication's `dataset`, `dt_refer`, `version`, `vintage_id`, `source_vintage_id`, `source_known_at`, `silent_revision`, `known_at`, basis and capture key unchanged, and `derived_from` is null. They are emitted only together with their publication, in the capture that writes it (cases 1 and 3, §4.3.3), and are never re-derived from `ctx.prior_facts`.

  `ctx.prior_derived` / `DerivedFactRow` and `PipelineStats.derived_rows` cover class 1 only. The rest of this section is about class 1.
- **Cross-filing derived rows are versioned like inputs (D3), one per knowledge instant.** Let `t` range over the `known_at` values of the inputs of a derivation. At each `t`, a derived row is written only if **every** input is the `LatestKnown` own version at `t` (ties broken by the frozen total order), and only if this pair of inputs was not already written. Its `known_at = t` (the max input `known_at`), its `known_at_basis` is the basis of the input whose `known_at` is `t` (if several inputs have `known_at = t` with different bases, the first in the order `capture_time`, `capture_floor`, `source_precision_unspecified`, `source_instant`, `source_date_next_day`, so a silent revision is never relabelled as official), `quality = 'derived'`, `derived_from` lists the inputs as `<dataset>:<stored vintage_id>` (the suffixed id for a silent revision, never `source_vintage_id`), and its `vintage_id` is `derived(<derived_from>)`. Example: `derived_from = "dfp:2024-12-31.v1|itr:2024-09-30.v1"` and `vintage_id = "derived(dfp:2024-12-31.v1|itr:2024-09-30.v1)"`. The latest input (max `known_at`) is always one of the components, so a derived row built on a silent revision takes that revision's `known_at` and basis (`capture_time` or `capture_floor`) and has a `vintage_id` distinct from every earlier derived row of the same key (E2 store D). A restatement or silent revision of either input yields a new derived row at its own `known_at`. Earlier derived rows stay visible to earlier `as_of`.
- **Pairs in commit order.** Because captures commit one at a time in ascending `captured_at` (§4.3.3), the derived pairs are exactly the pairs that were simultaneously `LatestKnown` in the committed store after some capture's commit. A pair that was never simultaneously latest in commit order is never written. Two derived rows of one key can share a `known_at` only when two different captures bring inputs with that same `known_at`. This needs an input captured before its connector instant (on the evening of its `DT_RECEB` day), so that its `known_at` is the connector instant and not its `captured_at`. The later-committed row is then the current belief, and the frozen order ranks it first (`ingested_at DESC`, which follows commit order); `ingested_before` reproduces the earlier one.
- **Where derivation runs (write path).** `normalize_cvm_capture` re-runs the class-1 derivation in every capture, over the union of `ctx.prior_facts` (committed own-filing facts of the issuers in the capture, §4.10) and the fact-writing publications of the capture itself. Case-4 publications write no facts and are never inputs. "Already written" means a class-1 row with the same `fundamentals_pit` natural key and the same `derived_from` exists in `ctx.prior_derived` (committed class-1 rows) or earlier in the same output; such a pair is skipped. A class-1 row carries the capture key of the capture that writes it. Every new pair has at least one input from that capture, so its `known_at` (the max input `known_at`) is at or after that capture's `captured_at` (rule (a)). A cross-archive derivation (Q4 = DFP FY − ITR YTD9M) therefore runs in whichever capture brings its last input. Because `prior_facts` and `prior_derived` hold committed rows only, rows of a capture that never committed are neither inputs nor "already written", and its immediate retry or the next capture re-derives them.
- **TTM** (flow currency metrics only) at `as_of` is the sum of the four most recent **consecutive** discrete quarters visible at `as_of` (`quality = Quarters`). Each quarter is its `LatestKnown` own or derived row; all inputs are read with `latest_per_key = false`. If four consecutive quarters are not available, it is the latest visible own FY with `quality = FyFallback` (matches SPEC-0015 §4.7). Otherwise it is the `NotVisible` outcome of the FY selection. `stale` is always computed, so a value from a cancelled or silent issuer is flagged rather than repeated silently. TTM is computed at read time and never stored. Stock metrics have no TTM. EPS is not summed.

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
pub enum ScaleMethod { EpsCrossCheck, Continuity, SameFilingIssued }
pub struct ShareCountObservation {
    pub filing: FilingRef, pub reference_date: Date, pub class: ShareClass, pub kind: ShareCountKind,
    pub raw_value: f64, pub scale: ShareScale, pub value_shares: Option<u64>,
    pub quality: ShareQuality, pub approx: bool,
}
```

`fundamentals_br::cvm_capital` parses the composição-do-capital CSV *(column literals: PF-5, U1)* from the same DFP/ITR ZIP bytes the connector fetched (`fetch_archive`). It uses the `FilingRef` of the publication classified in §4.3.3 (connector `version` and `source_known_at` from the index CSV of the same archive; stored `vintage_id`, `known_at` and basis from the classification). A case-4 publication writes no share-count row. Unit: **shares** (a count), never currency. Share counts are issuer-level facts: the dataset carries no FIGI (§4.1).

#### 4.5.2 Scale inference (deterministic, flagged `approx`)

The inference uses only inputs with `known_at <=` this filing's `known_at`, so the stored result is itself point-in-time. Candidate scales are `{1, 1000}`. Rules apply to `IssuedPaidIn` in this order; the first that yields exactly one passing scale wins.
1. **EPS cross-check** (same publication, i.e. same stored `vintage_id`, consolidated if available): applicable when `|net_income_parent| ≥ 1,000,000` BRL and every class with a non-zero count has `|eps_basic_<class>| ≥ 0.01`. For each scale *s*: `implied = Σ_class eps_basic_class × raw_issued_class × s`, `r(s) = |implied − net_income_parent| / |net_income_parent|`. A scale passes when `r(s) ≤ 0.10` (period-end vs weighted-average share counts explain the tolerance).
2. **Continuity:** the latest resolved `IssuedPaidIn` observation of the same issuer and class with `known_at <=` this filing's `known_at`. The expected ratio is `e = 1`, or the product of share-ratio factors of `Split`/`ReverseSplit`/`Bonus` events with `ex_date` in `(prev.reference_date, this.reference_date]` and `known_at <=` this filing's `known_at`. Those events are matched on the class FIGI whose `identity_known_at <=` this filing's `known_at` (§4.6.3). Without such a FIGI, `e = 1`. A scale passes when `raw × s / (prev × e) ∈ [0.5, 2.0]`.
3. Otherwise `ScaleUnresolved`: `value_shares = None`, `raw_value` kept. The observation is excluded from every per-share or market-cap computation.

`Treasury(class)` never gets an independent inference: it takes the scale resolved for `IssuedPaidIn(class)` of the same publication (same stored `vintage_id`) (`ScaleInferred { SameFilingIssued }`, or `Reported`), or `ScaleUnresolved` if that scale is unresolved. `OutstandingExTreasury(class) = IssuedPaidIn(class) − Treasury(class)` is emitted (`Derived`) only when both resolve. A negative result yields `ScaleUnresolved` with `approx = true`. The `Total` class is summed from `On` and `Pn` when the source total is absent. The issuer-level `Total`/`OutstandingExTreasury` is also projected into `fundamentals_pit` as metric `shares_outstanding` (unit `shares`) for SPEC-0015 `fa.shares_outstanding`. `OutstandingExTreasury` rows and this projection are same-filing derived rows (class 2, §4.4).

The pipeline processes filings of one issuer in ascending `known_at`. If a later ingestion (for example, a back-filled earlier filing) changes an inference, it writes a new row with the same `known_at`. The new row, and every class-2 row recomputed from it (`OutstandingExTreasury`, `shares_outstanding`), carries the capture key of the capture that writes it, so it is visible only from that capture's commit (§4.9). This is the only case where a class-2 row does not carry its publication's capture key. From then on the frozen order (`ingested_at` desc) selects it, and `ingested_before` reproduces the old one.

#### 4.5.3 Effective shares at a date (read time)

```rust
pub struct EffectiveShares { pub value: u64, pub quality: ShareQuality, pub approx: bool, pub stale: bool,
                             pub class_identity_known: bool }
pub fn shares_effective_at(issuer: &IssuerId, class: ShareClass, class_figi: Option<&Figi>, d: Date,
                           as_of: Timestamp, observations: &[ShareCountObservation],
                           events: &[CorporateActionEvent]) -> Result<Option<EffectiveShares>, FundamentalsError>;
```

Take the latest `OutstandingExTreasury` with `known_at <= as_of` and `reference_date <= d`. `class_figi` is the FIGI that the Strict universe reader resolves for the class at `as_of`; the caller passes it. When it is `Some`, multiply by the share-ratio factor of every `Split`/`ReverseSplit`/`Bonus` event (frozen `CorporateActionEvent`) of that FIGI with `ex_date ∈ (reference_date, d]` and `known_at <= as_of`. If any factor was applied, `quality = CorporateActionAdjusted` and `approx = true`. When `class_figi` is `None`, no event can be matched, so `class_identity_known = false` and `approx = true`. `stale = (d − reference_date) > 200 days`. Buybacks and issuances between filings are invisible to this function; the `approx` flag says so.

### 4.6 Brazilian listing universe (`universe.rs`)

#### 4.6.1 Sources
- **Cadastro** (`cad_cia_aberta.csv`, *URL and columns: PF-5, U1/U4*): issuer registration interval `[DT_REG, DT_CANCEL)`, status, CVM code. It is a current-state file without per-row receipt dates, so its rows get `known_at_basis = 'capture_time'`. It is fetched by `fundamentals_br::cvm_cad::fetch` through the **injected** gateway that the host built for `cvm_dados_abertos`, with that provider id, so it shares that rate-limit bucket. No new manifest and no new provider id. Every capture appends a `cvm_capture_log` row with `source = 'cad'`.
- **FCA `valor_mobiliario`** (fetched with `CvmDadosAbertos::fetch_archive(CvmDataset::Fca, year)`; *columns: PF-5, U1*): per security, the class, trading code, market, listing segment, and trading start and end dates. Rows inherit the `vintage_id`, `source_vintage_id`, `silent_revision`, `known_at`, basis, `source_known_at` and capture key of their FCA publication (§4.2, §4.3.3); a silently revised or late-captured FCA filing gives rows with `known_at` = its capture time and basis `capture_time`. Cadastro rows have null `vintage_id`, `source_vintage_id`, `silent_revision` and `source_known_at`, and carry the capture key of their cadastro capture. The horizon at `as_of` is the oldest FCA year among the FCA captures visible at `as_of` (F3). Before it, security-level history is not recoverable from CVM.
- **Rosetta** (`RosettaSnapshot`, public SPEC-0025 type): ticker → FIGI identity history (§4.6.3).

#### 4.6.2 Strict rule and completeness

```rust
pub struct UniverseQuery { pub date: Date, pub as_of: Timestamp, pub include_unresolved: bool }
pub struct UniverseResult {
    pub issuers: Vec<ListingRow>, pub securities: Vec<ListingRow>,
    pub completeness: Completeness, pub unresolved_rows: u32,
}
pub fn br_universe_at(q: &UniverseQuery, rows: &[ListingRow], captures: &[ArchiveCapture]) -> Result<UniverseResult, FundamentalsError>;
```

- **Strict (the only mode):** a listing row is visible when `known_at <= as_of` and `valid_from <= date < valid_to`. A security row shows its FIGI only when `identity_known_at <= as_of`. Otherwise it is unresolved at `as_of`, and so is every row whose latest visible identity state (first under the frozen `order_by` of §4.8) is unresolved. A `valid_to` is visible only through a row version known at `as_of`, so a future delisting is never revealed.
- **Completeness** (reasons in `IncompleteReason` declaration order, each at most once):
  - `PreCapture { source: CvmCadastro }`: no cadastro capture has `captured_at <= as_of`.
  - `PreCapture { source: CvmFca }`: no FCA capture has `captured_at <= as_of`.
  - `SourceHorizon`: FCA captures are visible, but `year(date)` precedes the oldest FCA year among them.
  - `IssuersWithoutSecurities { count }`: visible registered issuers on `date` have no visible security row.
  - `UnresolvedListings { count }`: visible security rows are unresolved at `as_of`.
  - Otherwise the verdict is `Complete`.
- Valid-time reconstruction (admitting rows learned after `as_of`) is **not** part of this Spec (§3, FP-10).

#### 4.6.3 Listing identity over the snapshot

```rust
pub struct ListingAliasView { /* built from RosettaSnapshot.aliases; std only */ }
pub struct IdentityState { pub from: Timestamp, pub identity: ListingIdentity }
impl ListingAliasView {
    pub fn from_snapshot(s: &RosettaSnapshot) -> Self;
    /// Point lookup at knowledge time `t`: DeterministicVerified versions in namespace ExchangeTicker(BVMF)
    /// with known_at <= t and (superseded_known_at is None or > t), whose valid interval [valid_from, valid_to)
    /// covers `valid_at` (the caller passes 00:00 America/Sao_Paulo of the civil date, computed in providers with
    /// global::time::wall_clock_in_tz, C5, C10).
    /// Exactly one canonical FIGI → Resolved.
    pub fn figi_on(&self, ticker: &str, valid_at: Timestamp, t: Timestamp) -> ListingIdentity;
    /// Identity history: figi_on evaluated at every distinct known_at / superseded_known_at of that symbol's
    /// BVMF alias versions that is <= known_by, ascending, with consecutive equal identities collapsed.
    /// Before the first state the ticker is unresolved.
    pub fn identity_history(&self, ticker: &str, valid_at: Timestamp, known_by: Timestamp) -> Vec<IdentityState>;
}
pub enum ListingIdentity { Resolved { figi: Figi }, Unresolved(UnresolvedReason) }
pub enum UnresolvedReason { NoVerifiedAlias, Ambiguous { candidates: u16 } }
```

Ingestion calls `identity_history(ticker, valid_at, known_by = ingested_at)` and, for each version of the source fact (each FCA filing version of the listing, or the snapshot of a member), writes one row per state (§4.1), including states whose `from` precedes that version's `known_at`. **Every** state, `Resolved` or `Unresolved`, stamps its row with `identity_known_at = state.from`. A transition to `Unresolved` (for example `Resolved(X)` from `t1`, then `Ambiguous` from `t2` when a second verified FIGI appears) is therefore a row with `identity_known_at = t2`: it is invisible before `t2` and supersedes `X` from `t2` on, and `build_interval_history` sees `t2` as an event (§4.7.3). `identity_known_at = NULL` is used only by the fallback `Unresolved` row, written when the first state starts after the version's `known_at` or there is no state at all; it covers the fact from its `known_at` until the first state, and the frozen order (`identity_known_at DESC NULLS LAST`, §4.8) ranks it below every stamped state. Tickers that are still unresolved at `ingested_at` are returned to the host in `PipelineOutput.unresolved` for `RosettaService::resolve` / `ingest_listing_history` (CS-3). A host re-run appends the new identity states. Unresolved rows are never published and never used as keys.

### 4.7 Index membership (`membership.rs`)

#### 4.7.1 Snapshots and completeness

```rust
pub struct IndexId(String);                       // frozen v1 set: "IBOV"; others by amendment
pub enum SnapshotKind { TheoreticalPortfolio, DailyPortfolio, Preview }
pub struct IndexSnapshot {
    pub snapshot_id: [u8; 32],                    // SHA-256 of the source file bytes
    pub index: IndexId, pub kind: SnapshotKind,
    pub effective_date: Date, pub declared_publication: Option<Date>,
    pub declared_publication_forced: bool,        // true only when the import set force_declared_publication (§4.7.1)
    pub known_at: Timestamp, pub known_at_basis: FundamentalsKnownAtBasis,
    pub structurally_truncated: bool, pub weight_sum_bp: u32, pub member_count: u32,
    pub ingest_generation: u32,
}
pub struct SnapshotMemberVersion {
    pub snapshot_id: [u8; 32], pub member_ordinal: u32,          // 1-based row order in the file
    pub ticker: String,                                           // raw B3 code; redistributable = false
    pub figi: Option<Figi>, pub identity_known_at: Option<Timestamp>,
    pub theoretical_qty: f64, pub weight_bp: u32,                 // Part. (%) × 100, rounded
    pub known_at: Timestamp,                                      // = the snapshot's known_at
    pub effective_date: Date,                                     // = the snapshot's effective_date (partition and date column, §4.8)
}
pub enum Completeness { Complete, Incomplete { reasons: Vec<IncompleteReason> } }
pub enum IncompleteReason {                       // declaration order = reporting order
    StructurallyTruncated,                        // footer missing or a row failed to parse
    WeightSumOutOfTolerance { sum_bp: u32 },      // outside [9_950, 10_050]
    UnresolvedMembers { count: u16, weight_bp: u32 },
    PreviewNotDefinitive,
    MissingExpectedRebalance { month: (i16, i8) },
    PreCapture { source: CaptureSource },         // universe only (§4.6.2)
    SourceHorizon,                                // universe only
    IssuersWithoutSecurities { count: u32 },      // universe only
    UnresolvedListings { count: u32 },            // universe only
}
pub fn snapshot_completeness(s: &IndexSnapshot, members_at_as_of: &[SnapshotMemberVersion]) -> Completeness;
```

- **Completeness is a read-time verdict**, never a stored column. A snapshot is `Complete` iff it parsed fully with its footer, `Σ weight_bp ∈ [9_950, 10_050]`, every member is resolved under its latest identity state visible at `as_of`, and `kind != Preview`. A snapshot that fails only on `UnresolvedMembers` is **structurally sound**.
- **known_at** (`fundamentals_br::known_at::snapshot_known_at(effective_date, declared_publication)`; the same rule for `TheoreticalPortfolio`, `DailyPortfolio` and `Preview`):
  - **Declared publication date `p`** (any `p` from `effective_date − 31 days` on, whether before, on or after `effective_date`; an earlier `p` only when forced, below): `known_at = next_day_start_sp(p)`, basis `user_declared_publication`, `approx`. A declared date is **never ignored**. It is date-only, so it always maps to the start of `p + 1` in `America/Sao_Paulo`. If `p > effective_date`, `known_at` follows `p`: the snapshot is known after it took effect, and nothing is rejected.
  - **Sanity bound on a declared date.** `b3_portfolio::parse` rejects a declared `p < effective_date − 31 days` with `FundamentalsBrError::DeclaredPublicationTooEarly { effective_date, declared }`, unless the caller sets `force_declared_publication = true`. A forced import is accepted unchanged and records `declared_publication_forced = true` on its snapshot row (§4.8). A typo can therefore not stamp a snapshot as known months too early without an explicit override.
  - **No declared date:** `known_at = next_day_start_sp(effective_date)`, basis `effective_date_next_day`. This is a conservative upper bound: B3 announces a theoretical portfolio through previews before it takes effect (F5), and the daily portfolio of day `D` is shown on or before `D` (PF-5, U5). If PF-5 finds that B3 publishes the daily portfolio of `D` only after `D`, the implementer stops and the Architect amends this rule for `DailyPortfolio` (as for U6). A user who knows a later publication must declare it, and the declared date then governs.
  - **No floor.** No snapshot ever gets a `known_at` on or before its own effective date from inference: this Spec cites no B3 rule that fixes when a theoretical portfolio is published, so the former `effective_date_floor` (00:00 São Paulo on the effective date) is removed. A future B3-citing amendment may add one for `TheoreticalPortfolio` only.
  - Import time is never used as `known_at`; it is `ingested_at`. Member rows repeat the snapshot's `known_at` and `known_at_basis`. E1 fixes the vectors.
  - **Frozen per snapshot.** Once a generation is published, `snapshot_id` fixes `(kind, effective_date, declared_publication, declared_publication_forced, known_at, known_at_basis)` for every later generation (§4.7.3). A declared date can therefore not be added or corrected by re-importing the same file; v1 has no correction path (Q3).
- **Raw tickers and B3 weights** are user-local data: rows carry `redistributable = false` (SPEC-0014 exports must drop them, CS-6). Nothing from a real portfolio file is ever committed.

#### 4.7.2 Manual import parser (`fundamentals_br::b3_portfolio`)

`parse(bytes: &[u8], index: IndexId, kind: SnapshotKind, effective_date: Date, declared_publication: Option<Date>, force_declared_publication: bool) -> Result<ParsedPortfolio, FundamentalsBrError>`. Input is decoded from Windows-1252 with `encoding_rs`. The layout *(PF-5, U5)* is frozen on a synthetic fixture. The user supplies `effective_date`, `kind`, the optional `declared_publication` and the force flag explicitly; the parser never infers them from a calendar. It applies the sanity bound of §4.7.1 first, then passes `declared_publication` to `snapshot_known_at` unchanged. Member rows keep their file order as `member_ordinal`.

#### 4.7.3 Intervals as a knowledge-stamped history

```rust
pub enum Continuity { Certain, Uncertain, LeftCensored }
pub struct MembershipIntervalVersion {
    pub index: IndexId, pub figi: Figi, pub valid_from: Date, pub valid_to: Option<Date>,
    pub known_at: Timestamp, pub known_at_basis: FundamentalsKnownAtBasis,
    pub identity_known_at: Option<Timestamp>,
    pub open_continuity: Continuity, pub close_continuity: Option<Continuity>,
    pub retracted: bool,
    pub opening_snapshot_id: [u8; 32], pub closing_snapshot_id: Option<[u8; 32]>,
}
pub fn build_interval_history(snapshots: &[IndexSnapshot], members: &[SnapshotMemberVersion]) -> Vec<MembershipIntervalVersion>;
```

- **Interval state at knowledge time `t`.** Take the non-`Preview` snapshots with `known_at <= t`, ordered by `effective_date`. Each member takes its latest identity state with `identity_known_at <= t` (or its unresolved row). Then:
  - A FIGI **opens** at the `effective_date` of the first snapshot that contains it after a snapshot that did not. If it is in the first snapshot, it opens there with `LeftCensored`.
  - A FIGI **closes** at the `effective_date` of the first later **structurally sound** snapshot that does not contain it. A truncated snapshot never closes an interval.
  - A boundary at `S_k` is `Certain` iff, at `t`, `S_k` and the previous non-preview snapshot are both `Complete`, and no expected rebalance month (January, May, September for `TheoreticalPortfolio`, F5) between them lacks a snapshot. Otherwise it is `Uncertain`.
- **Event times** are the distinct values of every snapshot `known_at` and every member `identity_known_at`, ascending. At each event `t` the builder compares the state at `t` with the state just before it. It emits one row per new or changed interval, keyed `(index, figi, valid_from)`. It also emits one row with `retracted = true` for each interval that no longer exists. Each emitted row has `known_at` = the max `known_at` of the snapshots that decided it and `identity_known_at` = the max `identity_known_at` of the identity states that decided it. By construction `greatest(known_at, identity_known_at) = t`. Its `known_at_basis` is that of the snapshot that supplies its `known_at`.
- **Readers** take, per `(index, figi, valid_from)`, the latest row under the frozen order (§4.8) among rows visible at `as_of`, and drop it if it is `retracted`. The answer at `as_of` is therefore exactly the interval state at the last event `<= as_of`.
- **Generations (ingestion axis).** Every intake rewrites the full set for the index as generation `g + 1`: a new portfolio import, or a re-run after Rosetta resolves members. The set is all snapshots imported so far, all member identity versions recomputed from all alias versions known at `ingested_at`, and the full interval history. Every row of a generation shares one `ingested_at`. A generation always contains every snapshot of the previous generation; v1 has no snapshot withdrawal.
- **Single-writer generation queue (frozen).** Generations of one index are built and committed by one host queue, strictly one at a time, like CVM captures (§4.3.3). Generation `g + 1` is normalized only after generation `g` has resolved (published, or failed and abandoned), with `ctx.prior_snapshots` read after that point. Two generations are never normalized concurrently, so no two attempts can publish different snapshot sets under one number.
- **Snapshot knowledge is frozen across generations.** For every `snapshot_id` in the latest published generation (`ctx.prior_snapshots`, §4.10), the new generation must carry the same `(kind, effective_date, declared_publication, declared_publication_forced, known_at, known_at_basis)`. If any of them differs (for example, a re-import of S1 that adds a declared publication date and would move its `known_at` later), `normalize_index_generation` fails closed with `FundamentalsBrError::SnapshotFrozenFieldChanged { snapshot_id, field }` and emits no batch, so the previous generation stays published. Reason: the generation CTE (§4.9) picks the latest generation among snapshot rows visible at `as_of`. If a later generation could move a snapshot's `known_at` later, a read between the old and new `known_at` would see only the old generation's row and fall back to an obsolete generation. With the tuple frozen, every snapshot of a generation is visible exactly when its copy in every later generation is visible, so the CTE always selects the latest published generation under the ingestion cutoff.
- **One atomic commit per generation.** A generation's rows are written members first, intervals next and snapshots last. All `index_snapshots` rows of one `(index_id, ingest_generation)` form **one batch and one Parquet file** in the fixed partition `year=0` (§4.8), written to a staging temp file and published by a single no-clobber rename (§4.9). Publishing that file is the commit; it names the generation by the pair `(ingest_generation, ingested_at)`. Member and interval files written before it are unpublished until then, and readers select rows only of the latest published pair (§4.9), so a reader concurrent with the write, or after a crash at any point, sees exactly the previous generation. If a write fails before the commit, readers keep serving the previous generation. The host may retry the generation (same number, new `ingested_at`) before it builds any other generation of the index (CS-3); the orphan member and interval files of the failed attempt carry the old `ingested_at`, match no published pair, and are never read. No obsolete row of an earlier generation is ever visible.

#### 4.7.4 Reader semantics

`members_at(index, date, as_of, policy)`: the **governing snapshot** is the latest non-preview snapshot with `effective_date <= date` and `known_at <= as_of`. Its members are their latest identity states visible at `as_of`, and its completeness is `snapshot_completeness` at `as_of`.
- **Expected rebalance (conservative, calendar-free).** For each month `M` in {January, May, September} whose day 1 lies in `(governing.effective_date, date]`, the reader checks for a non-`Preview` snapshot with `effective_date` in `M` and `known_at <= as_of`. If none exists, the reader adds `MissingExpectedRebalance { month: M }`. The rule may flag a rebalance on the days of `M` before its first Monday. It never misses one. A `Preview` never counts.
- With `CompletenessPolicy::RequireComplete` (default), any reason returns `Err(IncompleteSnapshot { snapshot_id, reasons })`. `AllowIncomplete` returns the resolved members and the reasons.

### 4.8 Datasets, Arrow schemas and Parquet layout (`core::fundamentals::arrow`)

```rust
pub struct DatasetSpec {
    pub name: &'static str,
    pub schema: fn() -> Schema,                 // full stored schema, including row_sha256
    pub natural_key: &'static [&'static str],
    pub order_by: &'static [&'static str],      // frozen total order (SQL fragments); last entry is "row_sha256 ASC"
    pub identity_axis: bool,                    // has identity_known_at; SQL adds the identity predicate (§4.9)
    pub generational: bool,                     // index datasets; SQL adds the generation filter (§4.9)
    pub tombstone: Option<&'static str>,        // "retracted" for index_membership_pit, "removed" for entity_map
    pub capture_committed: bool,                // rows visible only through their committed cvm_capture_log row (§4.9)
    pub partition: PartitionYear,               // which year directory a row is written to (table below)
    pub date_column: Option<&'static str>,      // column PitReadQuery.date_range filters on; None = no date_range
}
pub enum PartitionYear {
    Column(&'static str),                       // year of that Date32 column (UTC civil date for a timestamp column)
    Fixed0,                                     // year=0; one write = one file, never split
}
```

There is one `pub const` per dataset. Timestamps are `Timestamp(Nanosecond, "UTC")`, dates `Date32`. Files are written under `<parquet_root>/<name>/` with `parquet_partition_path(root, AssetClass::Eq, "BR", year)`, where `year` comes from the dataset's `partition`. Every dataset has `ingested_at` and `row_sha256` (`FixedSizeBinary(32)`). The storage writer fills `row_sha256` (§4.9).

| Dataset | `partition` | `date_column` |
|---|---|---|
| `fundamentals_accounts_pit` | `Column("period_end")` | `period_end` |
| `fundamentals_pit` | `Column("period_end")` | `period_end` |
| `share_counts_pit` | `Column("reference_date")` | `reference_date` |
| `cvm_filing_index_pit` | `Column("dt_refer")` | `dt_refer` |
| `cvm_capture_log` | `Column("captured_at")` (UTC year) | `None` |
| `entity_map` | `Column("valid_from")` | `valid_from` |
| `br_listing_pit` | `Column("valid_from")` | `valid_from` |
| `index_snapshots` | `Fixed0` (one file per generation, §4.7.3) | `effective_date` |
| `index_snapshot_members` | `Column("effective_date")` | `effective_date` |
| `index_membership_pit` | `Column("valid_from")` | `valid_from` |

`PIT` below abbreviates `greatest(known_at, coalesce(identity_known_at, known_at))`. It is the leading sort key only in `index_membership_pit`, where each event emits at most one row per key and `PIT` equals its strictly increasing event time `t` (§4.7.3). `br_listing_pit` and `index_snapshot_members` can hold several rows per key with equal `PIT` (several identity states before one fact version, or several fact versions before one identity state), so they sort by `known_at` first and `identity_known_at` second. `SRC` abbreviates `CASE source WHEN 'own_filing' THEN 0 ELSE 1 END`. In the column lists, `capture_source` uses the `cvm_capture_log.source` literals (`dfp`\|`itr`\|`fca`\|`cad`), and `capture_source`, `capture_year`, `captured_at` and `ingested_at` together are the capture key of §4.9. `source_known_at` is the connector instant (§4.2): an audit column, never a knowledge cutoff.

| Dataset | Columns (non-null unless `?`) | Natural key | Frozen `order_by` |
|---|---|---|---|
| `fundamentals_accounts_pit` | `issuer_scheme`, `issuer_id`, `cvm_code?`, `dataset`, `statement`, `consolidation`, `account_code`, `account_name`, `fixed_account?` bool, `period_start?`, `period_end`, `dt_refer`, `source` (`own_filing`\|`comparative`), `value` f64, `currency`, `version` u32, `vintage_id`, `source_vintage_id`, `known_at`, `known_at_basis`, `source_known_at`, `silent_revision` bool, `archive_sha256`, `filing_content_sha256`, `equity_column?`, `capture_source`, `capture_year?` i32, `captured_at`, `ingested_at`, `row_sha256` | issuer, dataset, statement, consolidation, account_code, equity_column, period_start, period_end | `known_at DESC`, `SRC ASC`, `version DESC`, `ingested_at DESC`, `row_sha256 ASC` |
| `fundamentals_pit` *(superset of SPEC-0015 §4.3)* | `open_data_id?` (null live), `issuer_scheme`, `issuer_id`, `metric`, `period_end`, `period_start?`, `fiscal_period` (`FY`/`Q1`..`Q4`), `fiscal_year` i32, `period_kind` (`discrete`\|`ytd`\|`fy`), `value` f64, `unit` (`currency`\|`currency_per_share`\|`shares`), `currency?` (ISO 4217 when mapped from `MOEDA`, else null), `consolidation`, `source`, `dataset?` (`dfp`\|`itr`; null for cross-filing derived rows), `dt_refer?` (null for cross-filing derived rows), `version?` u32 (null for cross-filing derived rows), `vintage_id`, `source_vintage_id?` (null for cross-filing derived rows), `silent_revision` bool (class 1: true iff any input has it, §4.4), `source_provider` (`cvm_dados_abertos`), `known_at`, `known_at_basis`, `source_known_at?` (null for cross-filing derived rows), `quality`, `approx` bool, `derived_from?`, `capture_source`, `capture_year?` i32, `captured_at`, `ingested_at`, `row_sha256` | issuer, metric, fiscal_period, fiscal_year, period_kind, consolidation | `known_at DESC`, `SRC ASC`, `version DESC NULLS LAST`, `ingested_at DESC`, `row_sha256 ASC` |
| `share_counts_pit` | `issuer_scheme`, `issuer_id`, `share_class`, `kind`, `reference_date`, `raw_value` f64, `scale`, `value_shares?` i64, `quality`, `approx` bool, `dataset`, `dt_refer`, `version` u32, `vintage_id`, `source_vintage_id`, `known_at`, `known_at_basis`, `source_known_at`, `silent_revision` bool, `archive_sha256`, `capture_source`, `capture_year?` i32, `captured_at`, `ingested_at`, `row_sha256` | issuer, share_class, kind, reference_date | `known_at DESC`, `version DESC`, `ingested_at DESC`, `row_sha256 ASC` |
| `cvm_filing_index_pit` | `dataset`, `issuer_scheme`, `issuer_id`, `cvm_code`, `dt_refer`, `version` u32, `vintage_id`, `source_vintage_id`, `known_at`, `known_at_basis`, `source_known_at`, `silent_revision` bool, `superseded` bool (case 4, §4.3.3), `filing_content_sha256`, `archive_sha256`, `capture_source`, `capture_year?` i32, `captured_at`, `ingested_at`, `row_sha256` | dataset, issuer, dt_refer, version | `known_at DESC`, `captured_at DESC`, `ingested_at DESC`, `row_sha256 ASC` |
| `cvm_capture_log` | `source` (`dfp`\|`itr`\|`fca`\|`cad`), `year?` i32 (null for `cad`), `archive_sha256`, `row_count` u64, `outcome` (`committed`\|`failed`), `prev_capture_source?`, `prev_capture_year?` i32, `prev_captured_at?`, `prev_ingested_at?` (together `prev_committed_capture`, §4.3.3; null on `failed` rows and on the first committed CVM capture), `captured_at`, `known_at` (= `captured_at`), `known_at_basis` (`capture_time`), `ingested_at`, `row_sha256` | source, year, captured_at | `known_at DESC`, `ingested_at DESC`, `row_sha256 ASC` |
| `entity_map` *(superset of SPEC-0015 §4.3)* | `figi`, `open_data_id?`, `lei?`, `isin?`, `mic?`, `asset_class?`, `country?`, `currency?`, `sector?` (null in v1), `name?`, `valid_from`, `valid_to?`, `known_at`, `known_at_basis` (`capture_time`), `issuer_scheme?`, `issuer_id?`, `cvm_code?`, `ticker`, `share_class?`, `resolution_state` (`verified`\|`pending`), `source`, `removed` bool, `ingested_at`, `row_sha256` | figi, ticker, valid_from | `known_at DESC`, `ingested_at DESC`, `row_sha256 ASC` |
| `br_listing_pit` | `issuer_scheme`, `issuer_id`, `cvm_code`, `figi?`, `identity_known_at?`, `ticker?`, `share_class?`, `market?`, `listing_segment?`, `level` (`issuer`\|`security`), `valid_from`, `valid_to?`, `known_at`, `known_at_basis`, `vintage_id?`, `source_vintage_id?`, `silent_revision?` bool, `source_known_at?` (the last four null for `cvm_cad` rows, non-null for `cvm_fca` rows), `resolution_state` (`verified`\|`unresolved`\|`not_applicable`), `unresolved_reason?`, `source` (`cvm_cad`\|`cvm_fca`), `capture_source`, `capture_year?` i32, `captured_at`, `ingested_at`, `row_sha256` | issuer, level, share_class, ticker, valid_from | `known_at DESC`, `identity_known_at DESC NULLS LAST`, `ingested_at DESC`, `row_sha256 ASC` |
| `index_snapshots` | `index_id`, `snapshot_id`, `kind`, `effective_date`, `declared_publication?`, `declared_publication_forced` bool, `known_at`, `known_at_basis`, `structurally_truncated` bool, `member_count` u32, `weight_sum_bp` u32, `redistributable` bool (=false), `ingest_generation` u32, `ingested_at`, `row_sha256` | index_id, snapshot_id | `known_at DESC`, `ingested_at DESC`, `row_sha256 ASC` |
| `index_snapshot_members` | `index_id`, `snapshot_id`, `member_ordinal` u32, `ticker` (raw), `figi?`, `identity_known_at?`, `resolution_state` (`verified`\|`unresolved`), `unresolved_reason?`, `theoretical_qty` f64, `weight_bp` u32, `effective_date` (= the snapshot's), `known_at`, `known_at_basis`, `redistributable` bool (=false), `ingest_generation` u32, `ingested_at`, `row_sha256` | index_id, snapshot_id, member_ordinal | `known_at DESC`, `identity_known_at DESC NULLS LAST`, `ingested_at DESC`, `row_sha256 ASC` |
| `index_membership_pit` *(superset of SPEC-0015 §4.3)* | `index_id`, `figi`, `valid_from`, `valid_to?`, `known_at`, `known_at_basis`, `identity_known_at?`, `open_continuity` (`certain`\|`uncertain`\|`left_censored`), `close_continuity?` (`certain`\|`uncertain`), `retracted` bool, `opening_snapshot_id`, `closing_snapshot_id?`, `ingest_generation` u32, `ingested_at`, `row_sha256` | index_id, figi, valid_from | `PIT DESC`, `ingested_at DESC`, `row_sha256 ASC` |

- `identity_axis = true` for `br_listing_pit`, `index_snapshot_members` and `index_membership_pit`. `generational = true` for the three `index_*` datasets. `tombstone` is `Some("retracted")` for `index_membership_pit`, `Some("removed")` for `entity_map`, and `None` elsewhere. `capture_committed = true` for `fundamentals_accounts_pit`, `fundamentals_pit`, `share_counts_pit`, `cvm_filing_index_pit` and `br_listing_pit`, and `false` elsewhere (`cvm_capture_log` is the commit itself; `entity_map` and the `index_*` datasets have their own write rules).
- **Capture-key invariant.** On every row of a capture-committed dataset, `captured_at <= known_at` (rule (a) and §4.4), except a §4.5.2 re-inference row and the class-2 rows recomputed from it, which are visible only from their capture's commit anyway. The commit join therefore never hides a row that its `known_at` alone would show, apart from that case.
- `vintage_id` and `source_vintage_id` are utf8 columns holding `sentinel_core::VintageId` values (§4.3.1). The writer and the `fundamentals_br` producers build them only through `VintageId::new`.
- **Derived classes in `fundamentals_pit`** (§4.4). A cross-filing derived row (class 1) has non-null `derived_from` and null `dataset`, `dt_refer`, `version`, `source_vintage_id` and `source_known_at`. A same-filing derived row (class 2) has null `derived_from` and carries every provenance column of its publication, like an own row. The vintage uniqueness test groups `fundamentals_pit` by its natural key **plus** `dataset` (§7), because a stored `vintage_id` carries no dataset prefix.
- `entity_map` rows are a projection (`identity::project_entity_map(&RosettaSnapshot, &[ListingRow], ingested_at)`): one row per `TickerAlias` version in `ExchangeTicker(BVMF)`, with `known_at` = that alias version's `known_at`. Every attribute is joined **at that instant `a` = the alias version's `known_at`**, on both knowledge axes. Instrument and issuer attributes come from the `InstrumentRecord`/`EntityProfile` versions with `known_at <= a`. BR listing attributes (`issuer_scheme`, `issuer_id`, `cvm_code`, `share_class`) come only from a `ListingRow` security row with the alias's ticker, `known_at <= a`, and a `Resolved` identity state to the alias's FIGI with `identity_known_at <= a`; among several, the first under the `br_listing_pit` frozen order. With no such row the listing columns are null. A listing row or identity learned after `a` never fills a row stamped `a`; it reaches `entity_map` only through a later alias version, and `br_listing_pit` remains the PIT source of listing attributes. (Fixture: the `ZZAA3` alias row of `2022-01-03T12:00:00Z` has null listing columns, because the FCA 2023 row is known only from `2023-06-01T03:00:00Z`.) A SPEC-0025 close-and-open writes the closing version under the same key with a later `known_at`, so the latest visible row per key is the current belief at `as_of`. `superseded_known_at` is never projected onto the row it supersedes, because it is a future fact relative to that row. `Pending` aliases are projected with `resolution_state = 'pending'` (SPEC-0015 `sq.entities.resolve` needs them). Non-BVMF aliases are out of scope in v1.
- **`entity_map` tombstones (append-only removal).** A projected key is never deleted and no file is rewritten. When an alias version projected under key `(figi, ticker, valid_from)` has `superseded_known_at = s` and no alias version under the **same** key has `known_at = s` (a FIGI correction, a rejected `Pending` alias, or any withdrawal; a SPEC-0025 close-and-open keeps its key and is not a removal), `project_entity_map` emits one tombstone row: the same key, `known_at = s`, `known_at_basis = 'capture_time'`, `removed = true`, the removed row's `resolution_state` and `source`, and null in every nullable attribute column. Every other row has `removed = false`. A `latest_per_key` read drops the key when its latest visible row has `removed = true` (the `tombstone` column, §4.9), so at `as_of < s` the alias is visible and from `s` on it is absent. A later alias version under the same key (`known_at > s`) re-opens it with a normal row. Re-projection is deterministic: the same snapshot yields the same tombstones.
- `natural_key`, `order_by`, `identity_axis`, `generational`, `tombstone` and `capture_committed` are schema metadata used by the generic SQL (§4.9). They hold no domain rule.

### 4.9 Storage writers and readers (`sentinel_storage::fundamentals`)

```rust
pub struct FundamentalsStore { /* parquet_root: PathBuf, duckdb_memory_limit_mb: u32 (default 256) */ }
impl FundamentalsStore {
    pub fn new(parquet_root: &std::path::Path, duckdb_memory_limit_mb: u32) -> Self;
    /// Pure Arrow→Parquet with the existing codec (C8): WriterProperties with dictionary disabled and no compression
    /// (uncompressed), the same settings as analytical::partitions. Appends row_sha256 to the producer batch and
    /// splits it by `partition` year (a Fixed0 batch is one file). Each file is written to a staging temp file in
    /// its target directory, created with tempfile::Builder::new().prefix(".sentinel-tmp-").suffix(".tmp")
    /// .tempfile_in(dir) (never NamedTempFile::new_in), so its name starts with ".sentinel-tmp-" (the SPEC-0027
    /// staging prefix that its GC recognises) and never ends in ".parquet"; synced, then published by
    /// one no-clobber rename to its content-addressed name (SHA-256 of the file bytes), the same pattern as
    /// analytical::partitions::commit_file (re-implemented here; analytical/** is reserved): never overwrite, and an
    /// identical batch is a no-op. No DuckDB is opened (compatible with the SPEC-0026 host rule).
    pub async fn write(&self, dataset: &DatasetSpec, batch: RecordBatch) -> Result<WrittenPartitions, StorageError>;
    /// Read-only: an in-memory DuckDB connection over read_parquet('<root>/<name>/**/*.parquet').
    pub async fn read(&self, q: PitReadQuery) -> Result<Vec<RecordBatch>, StorageError>;
}
pub struct PitReadQuery {
    pub dataset: &'static DatasetSpec,
    pub as_of: Timestamp,                      // the only knowledge cutoff; no constructor accepts another
    pub ingested_before: Option<Timestamp>,
    pub keys: KeyFilter,                       // issuers | figis | index_id | All (generational datasets require index_id)
    pub date_range: Option<(Date, Date)>,      // on the dataset's date column
    pub latest_per_key: bool,
}
```

- **`row_sha256`.** Producers build batches with the schema minus `row_sha256`. The writer appends, per row, the SHA-256 of a frozen encoding. For each remaining column in schema order: one null-flag byte; then, if not null, the little-endian bytes of integers, dates, timestamps and booleans, `f64::to_bits` little-endian for floats, `u32` length plus bytes for UTF-8, and raw bytes for fixed-size binary. It is a deterministic tie-breaker only, not a security boundary.
- **Generic SQL** (`sql.rs`; every fragment is bound, never interpolated from user input):

```sql
-- generational only: the latest published generation, named by (ingest_generation, ingested_at)
WITH gen AS (
  SELECT s.ingest_generation AS g, s.ingested_at AS g_ingested_at
  FROM read_parquet('<root>/index_snapshots/**/*.parquet') s
  WHERE s.known_at <= $as_of AND s.index_id = $index_id
    [AND s.ingested_at <= $ingested_before]
  ORDER BY s.ingest_generation DESC, s.ingested_at DESC
  LIMIT 1
)
SELECT t.* FROM read_parquet('<root>/<name>/**/*.parquet') t
  -- generational:
  JOIN gen ON t.ingest_generation = gen.g AND t.ingested_at = gen.g_ingested_at
WHERE t.known_at <= $as_of
  -- identity_axis:
  AND (t.identity_known_at IS NULL OR t.identity_known_at <= $as_of)
  -- capture_committed: the row's capture committed and the commit is visible
  AND EXISTS (SELECT 1 FROM read_parquet('<root>/cvm_capture_log/**/*.parquet') c
              WHERE c.known_at <= $as_of AND c.outcome = 'committed'
                AND c.source = t.capture_source AND c.year IS NOT DISTINCT FROM t.capture_year
                AND c.captured_at = t.captured_at AND c.ingested_at = t.ingested_at
                [AND c.ingested_at <= $ingested_before])
  -- ingested_before given:
  AND t.ingested_at <= $ingested_before
  AND <key and date filters>
-- latest_per_key:
QUALIFY row_number() OVER (PARTITION BY <natural_key> ORDER BY <order_by>) = 1
-- tombstone (outer query, latest_per_key only): WHERE NOT <tombstone column>  (retracted | removed)
```

- **Every** SQL statement, including the generation CTE and the commit subquery, carries `known_at <= $as_of` (storage AGENTS §5). There is no knowledge cutoff other than `as_of`; no SQL fragment references `source_known_at`. The generation CTE is invariant under the deletion of rows known after `as_of`: every generation contains every earlier snapshot with the same frozen `known_at` (§4.7.3), so the latest pair among the visible snapshot rows is always the latest published generation under the ingestion cutoff.
- **Committed captures only (capture-committed datasets, §4.8).** A row is returned only when a `committed` `cvm_capture_log` row with its capture key `(capture_source, capture_year, captured_at, ingested_at)` is visible. The host writes that row last (§4.10), so rows of a capture that crashed before its commit, and the rows of a failed attempt that a retry (same capture, new `ingested_at`) superseded, match no committed key and are never returned, at any `as_of`, by strategy reads or by the write-path reads that build `PipelineContext`. The subquery is invariant under the deletion of rows known after `as_of`, because it filters `c.known_at <= $as_of` itself. If `cvm_capture_log/` holds no `*.parquet` file, every read of a capture-committed dataset returns `Ok(vec![])`.
- **Published generations only (atomic commit, §4.7.3).** A generation is published when its single `index_snapshots` file is renamed into place. Member and interval rows are joined on the **pair** `(ingest_generation, ingested_at)` of that file, so rows written before the commit, and orphan rows of a failed attempt (same number, other `ingested_at`), are never returned. Staging temp files (`.sentinel-tmp-*.tmp`) never match the `*.parquet` glob. If no snapshot row of the index is visible at `as_of`, the CTE is empty and the read returns `Ok(vec![])`.
- **`latest_per_key = false` is mandatory** for `FirstReported`, derived-quarter inputs, `ttm_at`, scale-inference lookups, `cvm_capture_log` coverage, `build_interval_history` and every write-path read of §4.10. Readers built for those uses do not expose the flag. Coverage labels, `FirstReported`, TTM, scale handling, completeness and interval building are core functions applied to the returned batches; storage holds no domain rule.
- Results are Arrow `RecordBatch`es. Anything above 1,000 rows leaves the process only as Arrow IPC (S3/D4); no JSON serializer exists for these types.
- If the dataset directory is absent or holds no `*.parquet` file (only staging files, or nothing), the result is `Ok(vec![])` without opening DuckDB, and the caller maps it to `DatasetUnavailable` (SPEC-0015 semantics). For a generational dataset the same check also applies to `<root>/index_snapshots/`: with no published snapshot file, every read of the three `index_*` datasets returns `Ok(vec![])`, even when member or interval files exist.
- `date_range` filters `t.<date_column>` (§4.8). A `PitReadQuery` for a dataset whose `date_column` is `None` (`cvm_capture_log`) cannot be built with a `date_range`.

### 4.10 Providers pipeline (`sentinel_providers::fundamentals_br`)

```rust
pub struct CvmCapture<'a> {
    pub archive: &'a CvmRawArchive, pub dataset: CvmDataset, pub year: i32,
    /// The injected-Clock instant read AFTER fetch_archive returned the complete body (§4.2), as returned by
    /// fetch_cvm_capture. Never read at job start or before the request. A retry reuses it (retry_of below).
    pub captured_at: Timestamp,
    /// None for a new capture. For a retry: the archive_sha256 of the failed cvm_capture_log row of the attempt being
    /// retried (same source, year and captured_at). It must equal archive.archive_sha256, else CaptureRetryMismatch.
    pub retry_of: Option<[u8; 32]>,
}
pub struct FetchedCapture { pub archive: CvmRawArchive, pub captured_at: Timestamp }
pub struct PipelineContext<'a> {                       // every slice is a committed write-path read (below)
    pub listing_identity: &'a ListingAliasView, pub ingested_at: Timestamp,
    pub prior_shares: &'a [ShareCountObservation],     // share_counts_pit
    pub known_filings: &'a [KnownFiling],              // every cvm_filing_index_pit row (one per publication)
    pub known_archives: &'a [KnownArchive],            // every committed cvm_capture_log row, all sources (order check, §4.3.3)
    pub prior_facts: &'a [AccountFact],                // own-filing fundamentals_accounts_pit rows (derivation inputs, §4.4)
    pub prior_derived: &'a [DerivedFactRow],           // cross-filing (class 1) derived fundamentals_pit rows (§4.4)
    pub prior_snapshots: &'a [IndexSnapshot],          // index_snapshots rows of the latest published generation (§4.7.3)
    pub corporate_actions: &'a [CorporateActionEvent],
}
pub struct KnownFiling {                               // one cvm_filing_index_pit row = one publication (§4.3.3)
    pub dataset: CvmFilingKind, pub issuer: IssuerId, pub dt_refer: Date, pub version: u32,
    pub vintage_id: VintageId, pub source_vintage_id: VintageId, pub filing_content_sha256: [u8; 32],
    pub superseded: bool,                              // case 4: index row only, never raises the floor
    pub known_at: Timestamp, pub captured_at: Timestamp, pub ingested_at: Timestamp, pub row_sha256: [u8; 32],
}
pub struct KnownArchive { pub source: CaptureSource, pub year: Option<i32>, pub archive_sha256: [u8; 32],
                          pub captured_at: Timestamp, pub ingested_at: Timestamp }   // committed rows only
pub struct DerivedFactRow {                            // one cross-filing (class 1) derived fundamentals_pit row
    pub issuer: IssuerId, pub metric: Metric, pub fiscal_period: FiscalPeriod, pub fiscal_year: i32,
    pub period_kind: PeriodKind, pub consolidation: Consolidation,
    pub derived_from: String, pub vintage_id: VintageId, pub known_at: Timestamp,
}
pub struct PipelineOutput {
    pub batches: Vec<(&'static DatasetSpec, RecordBatch)>, // frozen write order (below); the host writes them in order
    pub entity_identifiers: Vec<(Cnpj, CvmCode)>,      // host forwards to RosettaService::link_entity_identifiers
    pub unresolved: Vec<UnresolvedListing>,            // host resolves through Rosetta, then re-runs (CS-3)
    pub prev_committed_capture: Option<CaptureKey>,    // latest committed capture of ctx.known_archives (also in the
                                                       // committed capture-log row); None for normalize_index_generation
                                                       // and for the first CVM capture ever
    pub failed_capture_log: Option<RecordBatch>,       // one-row outcome = 'failed' batch the host writes if a write of
                                                       // this output fails; None for normalize_index_generation
    pub stats: PipelineStats,                          // never persisted
}
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PipelineStats {                             // frozen; counts for one call
    pub rows_seen: u64,                                // source rows read from the archive or file
    pub rows_emitted: u64,                             // rows over all batches, the capture-log row included
    pub rows_deduplicated: u64,                        // fact rows dropped by the §4.3.3 row dedup
    pub first_publications: u32,                       // §4.3.3 case 1
    pub unchanged_filings: u32,                        // case 2
    pub silent_revisions: u32,                         // case 3
    pub superseded_version_revisions: u32,             // case 4, case-3 shape
    pub superseded_first_publications: u32,            // case 4, case-1 shape
    pub late_first_captures: u32,                      // case 1 with known_at > source_known_at (basis capture_time or capture_floor)
    pub derived_rows: u32,                             // §4.4 cross-filing (class 1) derived rows emitted
    pub scale_reported: u32, pub scale_inferred: u32, pub scale_unresolved: u32, // §4.5.2, IssuedPaidIn rows
    pub skipped_unchanged_archive: bool,               // archive identical to the most recent committed capture
}
#[non_exhaustive]
pub enum FundamentalsBrError {                         // frozen variants; `capture_log` = one cvm_capture_log row, outcome = 'failed'
    Connector { source: ProviderError, capture_log: Option<RecordBatch> },          // None only from fetch_cvm_capture/fetch_cadastro
    Parse { file: &'static str, line: u64, reason: String, capture_log: Option<RecordBatch> }, // None only from b3_portfolio::parse
    VintageIdCollision { vintage_id: VintageId, capture_log: RecordBatch },          // §4.3.3 case 3
    InvalidVintageId { value: String, capture_log: RecordBatch },                    // VintageId::new rejected a built id
    CaptureOutOfOrder { source: CaptureSource, year: Option<i32>, captured_at: Timestamp, latest_committed: Timestamp },
    CaptureRetryMismatch { expected: [u8; 32], actual: [u8; 32] },                   // retry_of != archive_sha256 (§4.10)
    CaptureContextStale { expected: Option<CaptureKey>, found: Option<CaptureKey> }, // check_capture_commit (§4.3.3)
    DeclaredPublicationTooEarly { effective_date: Date, declared: Date },            // §4.7.1 sanity bound
    SnapshotFrozenFieldChanged { snapshot_id: [u8; 32], field: &'static str },       // §4.7.3
    Internal { reason: String, capture_log: Option<RecordBatch> },                   // Arrow or core error; Some inside normalize_cvm_capture/normalize_cadastro
}
impl FundamentalsBrError { pub fn failed_capture_log(&self) -> Option<&RecordBatch>; }
pub fn normalize_cvm_capture(c: CvmCapture<'_>, ctx: &PipelineContext<'_>) -> Result<PipelineOutput, FundamentalsBrError>;
pub fn normalize_cadastro(bytes: &[u8], captured_at: Timestamp, ctx: &PipelineContext<'_>) -> Result<PipelineOutput, FundamentalsBrError>;
pub fn normalize_index_generation(index: IndexId, portfolios: &[ParsedPortfolio], ctx: &PipelineContext<'_>,
                                  generation: u32) -> Result<PipelineOutput, FundamentalsBrError>;
/// Commit guard (§4.3.3): Ok iff output.prev_committed_capture equals the latest committed capture that the host
/// has just re-read (None = no committed CVM capture yet); otherwise CaptureContextStale.
pub fn check_capture_commit(output: &PipelineOutput, latest_committed: Option<&CaptureKey>) -> Result<(), FundamentalsBrError>;
/// Calls CvmDadosAbertos::fetch_archive, then reads clock.now() once the complete body has been returned (§4.2).
pub async fn fetch_cvm_capture(cvm: &CvmDadosAbertos, dataset: CvmDataset, year: i32, clock: &dyn Clock)
                               -> Result<FetchedCapture, FundamentalsBrError>;
/// Returns (bytes, sha256, captured_at); captured_at is read from clock after the complete body (§4.2).
pub async fn fetch_cadastro(gateway: &HttpGateway, url: &str, clock: &dyn Clock)
                            -> Result<(Vec<u8>, [u8; 32], Timestamp), FundamentalsBrError>;
pub const CVM_ATTRIBUTION: &str = "Fonte: CVM — Portal Dados Abertos (dados.cvm.gov.br), ODbL";
```

- The `normalize_*` functions are pure and synchronous (no I/O, no clock). The host runs them inside `spawn_blocking`. ZIPs are streamed entry by entry (no full-archive `String`). Statement CSVs reuse the connector's `parse_statement_zip` with the filter's `as_of_date = None`: the connector must not pre-filter, and PIT filtering happens only in readers. `FilingRef` data comes from the connector's index CSV of the same archive.
- **Write-path reads.** The host builds every `PipelineContext` slice through `FundamentalsStore::read` with `as_of = Timestamp::MAX` and `latest_per_key = false`. These reads are write-path bookkeeping, never strategy reads, and their results never reach a consumer. Because `known_filings`, `prior_facts`, `prior_derived` and `prior_shares` come from capture-committed datasets, and `known_archives` holds only `committed` capture-log rows, every CVM slice holds **committed rows only** (§4.9). A read at `captured_at` would be wrong: a connector `known_at` can lie after the capture that saw the filing (a date-only `DT_RECEB` captured the same day), so such a filing would be classified again as a first publication. The host may restrict `prior_facts`, `prior_derived` and `prior_shares` to the issuers in the archive's index CSV; the output is the same.
- **Write order and commit (frozen).** `normalize_cvm_capture` and `normalize_cadastro` order `batches` as: `fundamentals_accounts_pit`, `share_counts_pit`, `br_listing_pit`, `fundamentals_pit` (own and derived rows), then `cvm_filing_index_pit`, then exactly one `cvm_capture_log` batch of one row with `outcome = 'committed'`, **last**. Every batch present is non-empty; an absent dataset is simply omitted. The host writes them in this order through `FundamentalsStore::write`. Right before the capture-log batch it calls `check_capture_commit` with the latest committed capture it has just re-read; on `CaptureContextStale` it writes no commit row (§4.3.3). Publishing the capture-log file is the capture's commit (§4.3.3, §4.9).
- **Failed write and retry (frozen).** If any write fails, the host writes nothing more for that capture except, best effort, `output.failed_capture_log` (one `outcome = 'failed'` row with the capture's `archive_sha256`). The capture is then resolved as failed. The host may **retry** it only **immediately**, before any other capture is normalized: same `captured_at`, byte-identical archive content, a new `ingested_at`, a fresh committed `PipelineContext`, and `retry_of = Some(archive_sha256 of that failed row)`. `normalize_cvm_capture` returns `CaptureRetryMismatch` if `retry_of` differs from the archive's `archive_sha256`. If no failed row was written, there is no retry: the host re-fetches, and that is a new capture with a new `captured_at`. Once any later capture has started, the failed capture is never retried, and if a later capture has committed, a retry is rejected as `CaptureOutOfOrder`. Cadastro captures are never retried: a failed cadastro capture is abandoned and the next one re-fetches. Either way the rows of the failed attempt match no committed capture key and are never read. Because classification depends only on the archive bytes, `captured_at` and committed rows, and no other capture can commit in between (single writer, §4.3.3), a retry reproduces the failed attempt's `vintage_id`, `known_at` and basis for every publication, and its class-1 derived rows too.
- **Errors.** On `Err`, the host writes `failed_capture_log()` alone when it is `Some` (one row, `outcome = 'failed'`, which commits nothing and is ignored by coverage, `known_archives` and the commit join) and nothing else. `CaptureOutOfOrder` and `CaptureRetryMismatch` carry no capture-log batch: the capture is rejected before it is examined. `CaptureContextStale` carries none either; the capture is abandoned.
- **Unchanged archive.** If `archive_sha256` equals that of the **most recent** committed capture (maximum `captured_at`) of the same `(source, year)` in `known_archives`, the output holds only the committed capture-log row and `stats.skipped_unchanged_archive = true`. A match with any **earlier** capture (A1 → A2 → A1) is normalized in full, so the return to earlier content is classified (§4.3.3 case 3, E2 store D).
- `normalize_index_generation` runs in the single-writer generation queue (§4.7.3). It receives **every** portfolio of the index (all imports so far, from the host's import store, CS-3) and emits the complete generation (§4.7.3), with exactly one `index_snapshots` batch, ordered last in `batches`, which the host writes as the commit. It first checks every snapshot against `ctx.prior_snapshots` and returns `SnapshotFrozenFieldChanged` (no batch) if a frozen field changed (§4.7.3). The host never reconstructs portfolios through a PIT reader, because a portfolio imported before its effective date has a future `known_at`.
- `fetch_cvm_capture` and `fetch_cadastro` are the only network functions. They take an injected connector or gateway and an injected `Clock`, and read the clock only after the complete body has been returned (§4.2). Nothing under `fundamentals_br/**` constructs `HttpGateway` or a transport.

### 4.11 Synthetic fixtures and worked examples

The real-world restatement and share-unit cases named in the PersonalBB audit (P-10) are replaced by the synthetic cases below; no real figure is reproduced. All fixtures are synthetic: fictitious issuers named `SINTETICA <X> S.A.`, CNPJs with valid check digits in the `90.000.000/0001-xx` range, CVM codes `99901`–`99904`, tickers `ZZ??n`, FIGIs `BBGSYNTH0…` with valid check digits. Files under `fundamentals_br/fixtures/` are named `synthetic_*` and contain the literal `SINTETICA`. ZIPs are assembled in memory at test time. No real company, figure or portfolio is copied.

| Issuer | CNPJ | CVM | Securities (ticker → FIGI) |
|---|---|---|---|
| SINTETICA ALFA S.A. | `90000000000184` | `99901` | `ZZAA3` → `BBGSYNTH0B16` |
| SINTETICA BETA S.A. | `90000000000265` | `99902` | `ZZBB3` → `BBGSYNTH0C23`, `ZZBB4` → `BBGSYNTH0D30` |
| SINTETICA GAMA S.A. | `90000000000346` | `99903` | `ZZCC3` → `BBGSYNTH0F44` |
| SINTETICA DELTA S.A. | `90000000000427` | `99904` | `ZZDD3` → `BBGSYNTH0G51` |
| *(index-only names)* | — | — | `ZZEE3` → `BBGSYNTH0H68`, `ZZFF3` → `BBGSYNTH0J73` |

**Rosetta fixture.** The fixture holds `DeterministicVerified` BVMF aliases:
- `ZZAA3`, `ZZBB3`, `ZZBB4`, `ZZCC3` and `ZZDD3`: `known_at 2022-01-03T12:00:00Z`, `valid_from 2010-07-01`, open.
- `ZZFF3`: `known_at 2025-08-25T12:00:00Z`, `valid_from 2025-08-25`.
- `ZZEE3`: one version `known_at 2025-08-20T12:00:00Z`, `valid_from 2025-08-20`. On `2025-10-01T12:00:00Z` (generation 2 only), it gets a SPEC-0025 close-and-open to a version with `valid_from 2025-04-28` (same FIGI).

**Capture convention (E2–E7).** Unless a capture is listed, each CVM filing's archive is captured, and committed, at its connector instant minus 2 hours: the evening of its `DT_RECEB` day in São Paulo (for example `2024-03-29T01:00:00Z` for `DT_RECEB 2024-03-28`). Such a capture precedes the connector instant, so case 1 keeps `known_at = source_known_at` with basis `source_precision_unspecified`, and every `known_at` written below is the connector instant unless a row says otherwise. Captures that would share a `captured_at` under this convention are spaced one minute apart in the order DFP, ITR, FCA, cadastro (still before the connector instant, so no `known_at` changes). A test harness acts as the single writer (§4.3.3): it normalizes and commits **all** captures of a store, across archives and sources, one at a time in ascending `captured_at`, and builds each `PipelineContext` from the committed rows only after the previous capture has resolved.

**E1 — knowledge time.**
- *Composed connector vectors (CS-1, SPEC-0010 A1).* A synthetic DFP ZIP runs through `global::cvm::parse_statement_zip` with the filter's `as_of_date = None`. Each `DT_RECEB` must give the connector `known_at` below, and `to_account_fact` must keep that instant unchanged in `source_known_at` with basis `source_precision_unspecified` (C2):

  | `DT_RECEB` | Branch | `known_at` |
  |---|---|---|
  | `2024-03-28` | date only: start of the next day in São Paulo, BRT UTC−03:00 | `2024-03-29T03:00:00Z` |
  | `2018-02-10` | date only: start of the next day in São Paulo, BRST UTC−02:00 in force until 2018-02-18 | `2018-02-11T02:00:00Z` |
  | `2024-03-28 18:30:15` | São Paulo wall-clock time | `2024-03-28T21:30:15Z` |
  | `2024-03-28T00:00:00Z` | explicit RFC 3339 instant | `2024-03-28T00:00:00Z` (unchanged) |
  | `DT_RECEB` empty, `DT_ENTREGA 2024-03-28` | `DT_ENTREGA` fallback, date only (C11) | `2024-03-29T03:00:00Z` |
  | `DT_RECEB` empty, `DT_ENTREGA 2018-02-10` | `DT_ENTREGA` fallback, date only, BRST | `2018-02-11T02:00:00Z` |
  | A multi-CSV ZIP whose statement CSV header has neither `DT_RECEB` nor `DT_ENTREGA`/`DATA_ENTREGA`, with an index CSV `DT_RECEB 2024-03-28` for the same `(CNPJ, DT_REFER, VERSAO)` | index CSV fallback (`needs_meta_lookup`, C11) | `2024-03-29T03:00:00Z` |
  | `DT_RECEB` and `DT_ENTREGA` columns present in the statement CSV header but both empty on the row (index CSV present or not) | none: a header with either column never uses the index lookup | `Err(FundamentalsBrError::Connector { capture_log: Some(_), .. })` |
  | Statement CSV header with neither column, and no index row for the key (or no index CSV) | none | `Err(FundamentalsBrError::Connector { capture_log: Some(_), .. })` |

  For each `Err` row, `failed_capture_log()` is one `cvm_capture_log` row with `outcome = 'failed'`, and no other batch exists.

  The test fails on a connector that still maps dates to midnight UTC or reads wall-clock time as UTC.
- *Case-1 knowledge time, rule (a)* (§4.3.3; one ALFA DFP filing with connector instant `source_known_at = 2024-03-29T03:00:00Z`, `DT_RECEB 2024-03-28`, first publication, no floor):

  | `captured_at` | `known_at` | `known_at_basis` | `stats.late_first_captures` |
  |---|---|---|---|
  | `2024-03-29T01:00:00Z` (22:00 on 2024-03-28 in São Paulo) | `2024-03-29T03:00:00Z` | `source_precision_unspecified` | 0 |
  | `2024-03-29T03:00:00Z` | `2024-03-29T03:00:00Z` | `source_precision_unspecified` | 0 |
  | `2024-03-29T03:00:00.000000001Z` | `2024-03-29T03:00:00.000000001Z` | `capture_time` | 1 |
  | `2024-04-01T12:00:00Z` | `2024-04-01T12:00:00Z` | `capture_time` | 1 |

  Every row keeps `source_known_at = 2024-03-29T03:00:00Z` and `vintage_id = source_vintage_id = 2023-12-31.v1`. The `capture_floor` basis is pinned by E2 store E.
- *Capture instant (§4.2, DEC-2).* `fetch_cvm_capture` and `fetch_cadastro` run against a scripted transport through `HttpGateway::with_transport` and a test clock that the transport advances. The clock reads `2024-10-07T12:00:00Z` when the request is sent; the transport advances it to `2024-10-07T12:07:00Z` and records that instant as "response received" before it returns the complete body. The test asserts `captured_at >= 2024-10-07T12:07:00Z` (the response-received instant) for both functions, and never `2024-10-07T12:00:00Z`.
- *Local B3 wrappers (calls into `global::time`, C10).*

  | Call | Result |
  |---|---|
  | `next_day_start_sp(2025-05-02)` | `2025-05-03T03:00:00Z` |
  | `next_day_start_sp(2018-02-10)` | `2018-02-11T02:00:00Z` |
  | `next_day_start_sp(2018-11-03)` | `2018-11-04T03:00:00Z`; 00:00 on 2018-11-04 does not exist, so the day starts at 01:00 BRST |

  Each result equals `global::time::date_known_at_in_tz(d, sao_paulo_tz())` for the same `d` (asserted).
- *B3 snapshot knowledge time* (`snapshot_known_at`, §4.7.1):

  | `kind` | `effective_date` | `declared_publication` | `known_at` | `known_at_basis` |
  |---|---|---|---|---|
  | `TheoreticalPortfolio` | `2025-01-06` | none | `2025-01-07T03:00:00Z` | `effective_date_next_day` |
  | `TheoreticalPortfolio` | `2025-05-05` | `2025-05-02` | `2025-05-03T03:00:00Z` | `user_declared_publication` |
  | `DailyPortfolio` | `2025-03-10` | none | `2025-03-11T03:00:00Z` | `effective_date_next_day` |
  | `DailyPortfolio` | `2025-03-10` | `2025-03-12` (after the effective date) | `2025-03-13T03:00:00Z` (follows the declared date) | `user_declared_publication` |
  | `DailyPortfolio` | `2018-02-09` (BRST, UTC−02:00) | none | `2018-02-10T02:00:00Z` | `effective_date_next_day` |
  | `TheoreticalPortfolio` | `2018-01-02` | `2017-12-29` (BRST) | `2017-12-30T02:00:00Z` | `user_declared_publication` |
  | `DailyPortfolio` | `2018-11-05` | `2018-11-03` | `2018-11-04T03:00:00Z` (DST gap: 01:00 BRST) | `user_declared_publication` |
  | `Preview` | `2025-09-01` | none | `2025-09-02T03:00:00Z` | `effective_date_next_day` |
  | `TheoreticalPortfolio` | `2025-05-05` | `2025-04-04` (exactly 31 days before; accepted) | `2025-04-05T03:00:00Z` | `user_declared_publication` |
  | `TheoreticalPortfolio` | `2025-05-05` | `2025-04-03` (32 days before), not forced | `Err(DeclaredPublicationTooEarly { effective_date: 2025-05-05, declared: 2025-04-03 })` | — |
  | `TheoreticalPortfolio` | `2025-05-05` | `2025-04-03`, `force_declared_publication = true` | `2025-04-04T03:00:00Z`, `declared_publication_forced = true` | `user_declared_publication` |

  **São Paulo midnight boundary** (snapshot S1 of E6, `known_at 2025-01-07T03:00:00Z`): S1 and its members and interval rows 1–4 are invisible at `as_of 2025-01-07T00:00:00Z` (midnight UTC, still 2025-01-06 21:00 in São Paulo) and at `2025-01-07T02:59:59.999999999Z` (23:59:59.999999999 on 2025-01-06 in São Paulo), and visible at `2025-01-07T03:00:00Z` (00:00 on 2025-01-07 in São Paulo).

**E2 — versions, comparatives, visibility** (ALFA, `revenue`, FY2023, consolidated, BRL million):
- **Filings.**
  - v1: `DT_RECEB 2024-03-28` → `known_at 2024-03-29T03:00:00Z`, value **1,000**.
  - v2: `DT_RECEB 2024-08-15` → `2024-08-16T03:00:00Z`, value **950**.
  - The FY2024 DFP v1 (`DT_RECEB 2025-03-27` → `2025-03-28T03:00:00Z`) carries a `PENÚLTIMO` FY2023 row of **940**.
- **Store A.** DFP 2023 archive captured at `2024-03-25T12:00:00Z` (no ALFA filing yet), `2024-03-29T01:00:00Z` (v1) and `2024-08-16T01:00:00Z` (v2), each on the evening of its `DT_RECEB` day; DFP 2024 archive captured at `2025-03-28T01:00:00Z`. Every `known_at` is the connector instant (capture convention).

  | `as_of` | `LatestKnown` | `FirstReported` |
  |---|---|---|
  | `2024-03-29T02:59:59Z` | `NotVisible { Captured }` | `NotVisible { Captured }` |
  | `2024-06-28T21:00:00Z` | 1,000 | 1,000 |
  | `2024-09-02T21:00:00Z` | 950 | 1,000 |
  | `2025-04-01T21:00:00Z` | 940 (`source = comparative`) | 1,000 |

- **Store B — late first capture (rule (a)).** The first capture of the DFP 2023 archive is at `2024-10-07T12:00:00Z`, and that archive holds only v2 (950). Case 1 writes `vintage_id 2023-12-31.v2`, `known_at 2024-10-07T12:00:00Z`, basis `capture_time`, `source_known_at 2024-08-16T03:00:00Z`.

  | `as_of` | Both modes |
  |---|---|
  | `2024-06-28T21:00:00Z` | `NotVisible { PreCapture }`, value null, **never 950** |
  | `2024-09-02T21:00:00Z` | `NotVisible { PreCapture }`, value null, **never 950** (the connector instant is not a cutoff) |
  | `2024-10-07T12:00:00Z` | 950 |

- **Store C.** v1 (captured `2024-03-29T01:00:00Z`) and v3 (`DT_RECEB 2024-11-20` → `2024-11-21T03:00:00Z`, value 960, captured `2024-11-21T01:00:00Z`) are stored; v2 was never captured.

  | `as_of` | `LatestKnown` | `FirstReported` |
  |---|---|---|
  | `2024-09-02T21:00:00Z` | 1,000 (no flag of any kind) | 1,000 |
  | `2024-11-22T21:00:00Z` | 960 | 1,000 |

- **Store D — silent revisions (§4.3.3).** Store D is the E3 fixture (which uses store A for FY2023) plus five more captures of the DFP 2023 archive. In each, ALFA's FY2023 `VERSAO` stays `2`. `<h1>` and `<h2>` are the first 12 lowercase hex characters of the computed `filing_content_sha256` of the 950 and 955 contents; the test computes them, asserts they match `^[0-9a-f]{12}$` and differ, and uses them in the expected ids.

  | Capture (`captured_at`) | Content | Case | `vintage_id` | `known_at` | `known_at_basis` | `silent_revision` |
  |---|---|---|---|---|---|---|
  | `2024-08-16T01:00:00Z` (store A) | 950 | 1 | `2023-12-31.v2` | `2024-08-16T03:00:00Z` | `source_precision_unspecified` | false |
  | `2024-10-07T12:00:00Z` | 955 | 3 | `2023-12-31.v2+<h2>` | `2024-10-07T12:00:00Z` | `capture_time` | true |
  | `2024-10-14T12:00:00Z` | 955 (archive identical to the most recent committed capture) | skipped | nothing written but the committed capture-log row; `stats.skipped_unchanged_archive = true` | — | — | — |
  | `2024-11-04T12:00:00Z` | 950 (back to the first content) | 3 | `2023-12-31.v2+<h1>` | `2024-11-04T12:00:00Z` | `capture_time` | true |
  | `2024-12-02T12:00:00Z` | 955 again | 3 | `2023-12-31.v2+<h2>.r2` | `2024-12-02T12:00:00Z` | `capture_time` | true |
  | `2025-01-06T12:00:00Z` | 950 again (A → B → A → B → A) | 3 | `2023-12-31.v2+<h1>.r2` (the full id `+<h1>.r2` is unused; never `.r3`) | `2025-01-06T12:00:00Z` | `capture_time` | true |

  The fixture builds the archives as deterministic in-memory ZIPs in which ALFA's filing is the only change. The test asserts that the `2024-11-04T12:00:00Z` and `2025-01-06T12:00:00Z` archive bytes (and `archive_sha256`) equal those of the `2024-08-16T01:00:00Z` capture, and the `2024-12-02T12:00:00Z` bytes equal those of the `2024-10-07T12:00:00Z` capture. All three are still classified as case 3, because the unchanged-archive skip compares only with the most recent committed capture (§4.10), and `stats.skipped_unchanged_archive` is `false` for all three.

  Every row has `source_vintage_id = 2023-12-31.v2`. Reads of `revenue` FY2023 (`FirstReported` is 1,000 at every `as_of` below):

  | `as_of` | `LatestKnown` | `vintage_id` |
  |---|---|---|
  | `2024-10-07T11:59:59Z` | 950 | `2023-12-31.v2` |
  | `2024-10-07T12:00:00Z` | 955 | `2023-12-31.v2+<h2>` |
  | `2024-11-05T21:00:00Z` | 950 | `2023-12-31.v2+<h1>` |
  | `2024-12-02T21:00:00Z` | 955 | `2023-12-31.v2+<h2>.r2` |
  | `2025-01-06T21:00:00Z` | 950 | `2023-12-31.v2+<h1>.r2` |

  Derived Q4 2023 (`FY − ITR 3Q23 YTD9M 700`) has exactly six rows, with six distinct `vintage_id`s: 300 and 250 (as in E3), then 255 (`known_at 2024-10-07T12:00:00Z`, `capture_time`, `vintage_id derived(dfp:2023-12-31.v2+<h2>|itr:2023-09-30.v1)`), 250 (`2024-11-04T12:00:00Z`, `derived(dfp:2023-12-31.v2+<h1>|itr:2023-09-30.v1)`), 255 (`2024-12-02T12:00:00Z`, `derived(dfp:2023-12-31.v2+<h2>.r2|itr:2023-09-30.v1)`) and 250 (`2025-01-06T12:00:00Z`, `derived(dfp:2023-12-31.v2+<h1>.r2|itr:2023-09-30.v1)`). Each has `silent_revision = true` (class 1, §4.4) except the first two. `ttm_at(ALFA, revenue, as_of 2024-10-08T21:00:00Z)` = 230 + 255 + 200 + 250 = **935** (store A gives 930), and its `components` contain `derived(dfp:2023-12-31.v2+<h2>|itr:2023-09-30.v1)`.
- **Store E — silent revision captured before the rule-derived `known_at`.** BETA DFP 2024 v1 has `DT_RECEB 2025-03-27` (`known_at 2025-03-28T03:00:00Z`) and is first captured at `2025-03-27T20:00:00Z` (case 1, `vintage_id 2024-12-31.v1`). A capture at `2025-03-27T23:00:00Z` shows changed content (case 3): `vintage_id 2024-12-31.v1+<hb>`, `known_at 2025-03-28T03:00:00.000000001Z` (`max(captured_at, floor + 1 ns)`), basis `capture_floor` (the floor term won, §4.3.3). At `as_of 2025-03-28T03:00:00Z` `LatestKnown` returns the first content; from `2025-03-28T03:00:00.000000001Z` on, the revision.
- **Store F — silent revision before the first capture (rule (a), V3/V7).** ALFA DFP 2023 v2 has `DT_RECEB 2024-08-15` (`source_known_at 2024-08-16T03:00:00Z`) and content 950 at that date. CVM changes it to 955 on 2024-09-20 without bumping `VERSAO`. Sentinel's first capture of the DFP 2023 archive is at `2024-10-07T12:00:00Z` and shows 955 (the archive holds no v1). Case 1 writes `vintage_id 2023-12-31.v2`, value 955, `known_at 2024-10-07T12:00:00Z`, basis `capture_time`, `source_known_at 2024-08-16T03:00:00Z`, `stats.late_first_captures = 1`.

  | `as_of` | Both modes |
  |---|---|
  | `2024-09-02T21:00:00Z` | `NotVisible { PreCapture }`; **never 955 and never 950** |
  | `2024-09-25T21:00:00Z` | `NotVisible { PreCapture }` |
  | `2024-10-07T12:00:00Z` | 955 |

  The counter-example (the round-3 rule, case 1 with the connector `known_at`) returns 955 at `2024-09-02T21:00:00Z`; the test runs it through a test-only override and asserts that the look-ahead check fails on it. **Capture order:** in the same store, normalizing a capture at `2024-10-14T12:00:00Z` first and then the `2024-10-07T12:00:00Z` capture returns `Err(CaptureOutOfOrder { latest_committed: 2024-10-14T12:00:00Z, .. })` with no batch and no capture-log row. The order is global: an ITR 2024 capture committed at `2024-10-14T12:00:00Z` makes the same DFP 2023 capture at `2024-10-07T12:00:00Z` out of order too.
- **Store G — superseded version in one multi-version archive (case 4, U2, V5).** Store A up to v1 (committed `2024-03-29T01:00:00Z`, `known_at 2024-03-29T03:00:00Z`, 1,000). A capture at `2024-08-19T12:00:00Z` holds both v1, silently changed to 1,005, and the new v2 (950, `source_known_at 2024-08-16T03:00:00Z`). The pipeline processes v1 first; `vmax = 2` comes from the current capture.

  | Filing | Case | `vintage_id` | `known_at` | `known_at_basis` | Rows written |
  |---|---|---|---|---|---|
  | v1 (1,005) | 4 (case-3 shape) | `2023-12-31.v1+<hv1>` | `2024-08-19T12:00:00Z` | `capture_time` | `cvm_filing_index_pit` only, `superseded = true`, `silent_revision = true` |
  | v2 (950) | 1 | `2023-12-31.v2` | `2024-08-19T12:00:00Z` (`max(2024-08-16T03:00:00Z, captured_at, floor + 1 ns)`) | `capture_time` | facts, `fundamentals_pit`, index |

  `stats.superseded_version_revisions = 1`, `stats.first_publications = 1`, `stats.late_first_captures = 1`. No `fundamentals_accounts_pit`, `fundamentals_pit` or `share_counts_pit` row has `vintage_id 2023-12-31.v1+<hv1>`. `LatestKnown` returns 950 (`2023-12-31.v2`) at every `as_of >= 2024-08-19T12:00:00Z` and 1,000 before it; 1,005 is never returned. `FirstReported` returns 1,000.
- **Store H — crash before the commit, then a later capture or a retry (V1/V12).** Store D up to its first row (committed). Capture C2 at `2024-10-07T12:00:00Z` (955) runs with `ingested_at I1`. The host writes the `fundamentals_accounts_pit` and `fundamentals_pit` batches (own rows and the derived Q4 row `derived(dfp:2023-12-31.v2+<h2>|itr:2023-09-30.v1)`), then fails before `cvm_filing_index_pit` and `cvm_capture_log`. It writes `output.failed_capture_log` (one `failed` row with C2's `archive_sha256`).
  - *Later capture.* The host abandons C2. Capture C3 at `2024-10-14T12:00:00Z` shows 955, and its committed context has no `+<h2>` publication, so it is case 3: `2023-12-31.v2+<h2>`, `known_at 2024-10-14T12:00:00Z`, and a derived row with the same derived `vintage_id` at that `known_at`. The orphan C2 rows carry the same ids with `known_at 2024-10-07T12:00:00Z` but match no committed capture key and are never returned. `LatestKnown` returns 950 at `2024-10-10T21:00:00Z` and 955 from `2024-10-14T12:00:00Z`.
  - *Retry.* Instead, the host retries C2 immediately (same bytes and `captured_at`, `ingested_at I2`, `retry_of` = the failed row's `archive_sha256`), before any other capture is normalized. Its batches equal attempt 1's after projecting out `ingested_at`, `row_sha256` and the capture-log row (same ids, `known_at 2024-10-07T12:00:00Z`, basis, and the same class-1 derived rows, since no other capture committed in between). A retry with other bytes, or with a `retry_of` that differs from the archive's SHA-256, returns `CaptureRetryMismatch` with no batch. After C3 commits, a retry of C2 returns `CaptureOutOfOrder`.
- **Store I — interleaving guard (§4.3.3).** Store D up to its first row (C1, `2024-08-16T01:00:00Z`, committed). A test harness breaks the single-writer rule on purpose. It normalizes C2 (`2024-10-07T12:00:00Z`, 955) and then C3 (`2024-10-14T12:00:00Z`, 955) from the same committed context, so both outputs have `prev_committed_capture` = C1's key, and C3 is classified as case 3 with `2023-12-31.v2+<h2>` at `known_at 2024-10-14T12:00:00Z`.
  - *C2 commits first.* `check_capture_commit(C2, latest = C1)` is `Ok`; the host writes C2 in full. Then `check_capture_commit(C3, latest = C2)` returns `Err(CaptureContextStale { expected: Some(C1), found: Some(C2) })`, and C3 writes no commit row. Re-normalizing C3 from the new committed context skips it as an unchanged archive (identical to C2, the most recent committed capture): only its committed capture-log row, no new publication.
  - *C3 commits first.* `check_capture_commit(C3, latest = C1)` is `Ok`. Then `check_capture_commit(C2, latest = C3)` returns `CaptureContextStale`, and re-normalizing C2 returns `CaptureOutOfOrder { latest_committed: 2024-10-14T12:00:00Z, .. }`.
  - *Variant (revert).* C3 shows 950 instead. In the C2-first order, C3 is stale and, re-normalized, is case 3 with `2023-12-31.v2+<h1>`; the revert is never lost.
  - In each commit order and in the revert variant, taken separately, uniqueness checks (a)–(c) of §7 hold on the union of that history's committed batches: `2023-12-31.v2+<h2>` has exactly one `known_at`, and so does `derived(dfp:2023-12-31.v2+<h2>|itr:2023-09-30.v1)`.
- **Pruning invariance.** Every result above is identical after deleting every row with `known_at > as_of` from every dataset (`cvm_capture_log` included).

**E3 — discrete quarters, Q4, TTM** (ALFA, `revenue`, BRL million, fiscal year = calendar year):
- **2024 quarters and Q4.**
  - ITR 1Q24 (`known_at 2024-05-10T03:00:00Z`): 3M = 200.
  - ITR 2Q24 (`2024-08-09T03:00:00Z`): 3M = 250, YTD = 450.
  - ITR 3Q24 (`2024-11-08T03:00:00Z`): 3M = 260, YTD = 710.
  - DFP 2024 (`2025-03-28T03:00:00Z`): FY = 1,000 → **Q4 2024 = 1,000 − 710 = 290**, `known_at 2025-03-28T03:00:00Z`, `derived_from "dfp:2024-12-31.v1|itr:2024-09-30.v1"`.
  - ITR 1Q25 (`2025-05-09T03:00:00Z`): 3M = 230.
- **Q4 2023.** FY2023 versions are as in E2 (store A), and ITR 3Q23 YTD9M = 700 (known `2023-11-10T03:00:00Z`).
  - Q4 2023 = 1,000 − 700 = **300** (`known_at 2024-03-29T03:00:00Z`).
  - A second derived version **250** (`known_at 2024-08-16T03:00:00Z`).
  - Exactly these two derived versions exist: the comparative 940 never feeds a derivation.
- **TTM.** Synthetic Q2/Q3 2023 3M values are 240/230. Every TTM below has `quality = Quarters` and `stale = false`.

  | `as_of` | Quarters summed | TTM | `last_period_end` (age) |
  |---|---|---|---|
  | `2024-06-28T21:00:00Z` | Q2 2023 + Q3 2023 + Q4 2023 (300) + Q1 2024 (200) | **970** | 2024-03-31 (89 days) |
  | `2025-01-15T21:00:00Z` | 250 + 200 + 250 + 260 | **960** | 2024-09-30 (107 days) |
  | `2025-03-31T21:00:00Z` | 200 + 250 + 260 + 290 | **1,000** | 2024-12-31 (90 days) |
  | `2025-05-12T21:00:00Z` | 250 + 260 + 290 + 230 | **1,030** | 2025-03-31 (42 days) |

- **DFC.** `operating_cash_flow` YTD 120 / 200 / 330 and FY 500 give discrete quarters **120, 80, 130, 170**.
- **FY fallback.** BETA has DFP 2024 only for `revenue` (FY 2,000, `known_at 2025-03-28T03:00:00Z`, no ITR rows).
  - `ttm_at(as_of 2025-04-15T21:00:00Z)` → 2,000, `FyFallback`, `last_period_end 2024-12-31`, `stale = false` (105 days).
  - `ttm_at(as_of 2025-09-30T21:00:00Z)` → 2,000, `FyFallback`, `stale = true` (273 days).

**E4 — share-scale inference:**
- **ALFA** (reference date 2024-12-31, DFP 2024 v1, `known_at 2025-03-28T03:00:00Z`). Raw ON issued **500,000**, PN 0, ON treasury **10,000**; `net_income_parent` = 100,000,000 BRL; `eps_basic_on` = 0.2041.
  - s = 1: implied 102,050 → r = 0.99898 ✗.
  - s = 1,000: implied 102,050,000 → r = 0.0205 ✓ → `Thousand`, `ScaleInferred { EpsCrossCheck }`, `approx = true`.
  - Issued 500,000,000. Treasury 10,000,000 (`ScaleInferred { SameFilingIssued }`). **Outstanding ex-treasury 490,000,000** (`Derived`).
- **BETA** (same DFP 2024). Raw ON 1,200,000,000, PN 800,000,000; EPS ON 0.50, PN 0.55; `net_income_parent` 1,040,000,000. s = 1: r = 0 ✓; s = 1,000 ✗ → `Unit`, `ScaleInferred { EpsCrossCheck }`.
- **GAMA** (ITR 1Q25). Raw ON 3,000,000; `eps_basic_on` 0.0001, below 0.01, so the cross-check does not apply. The prior resolved issued count is 3,000,000,000 (DFP 2024), with no share-ratio event. s = 1: 0.001 ✗; s = 1,000: 1.0 ✓ → `Thousand`, `ScaleInferred { Continuity }`.
- **DELTA** (DFP 2018 v1, `DT_RECEB 2019-03-28` → `known_at 2019-03-29T03:00:00Z`, the first filing in the store). The cross-check does not apply and there is no prior observation → `ScaleUnresolved`, `value_shares = null`, raw 7,500,000 kept.

**E5 — effective shares.** ALFA has a 2:1 `Split` on `BBGSYNTH0B16`, `ex_date 2025-06-02`, `known_at 2025-05-20T22:00:00Z`. The latest outstanding count is 490,000,000 from ITR 1Q25 (`reference_date 2025-03-31`, `known_at 2025-05-09T03:00:00Z`). Every call passes `class_figi = Some(BBGSYNTH0B16)`.

| `d` | `as_of` | Result |
|---|---|---|
| `2025-06-30` | `2025-06-30T21:00:00Z` | **980,000,000**, `CorporateActionAdjusted`, `approx = true` |
| `2025-05-19` | `2025-05-19T21:00:00Z` | 490,000,000 (split not yet known) |
| `2025-05-30` | `2025-05-30T21:00:00Z` | 490,000,000 (split known, but its ex-date is after `d`) |
| `2025-12-01` | `2025-12-01T21:00:00Z` | 980,000,000 with `stale = true` (245 days; no newer filing stored) |
| `2025-06-30` | `2025-06-30T21:00:00Z`, `class_figi = None` | 490,000,000, `class_identity_known = false`, `approx = true` |

**E6 — index membership** (`IBOV`, synthetic files). Generation 1 imports all four files together, `ingested_at 2025-09-02T12:00:00Z`.
- **Snapshots.**
  - **S1** `TheoreticalPortfolio`, effective **2025-01-06** (Monday), no declared publication → `known_at 2025-01-07T03:00:00Z` (`effective_date_next_day`). Members ZZAA3 4,000 bp, ZZBB4 3,000, ZZCC3 2,000, ZZDD3 1,000 (Σ 10,000).
  - **S2** effective **2025-05-05** (Monday), declared publication 2025-05-02 → `known_at 2025-05-03T03:00:00Z` (`user_declared_publication`, approx). Members ZZAA3 4,500, ZZBB4 3,000, ZZCC3 1,500, ZZEE3 1,000. In generation 1, ZZEE3 on 2025-05-05 has no identity state (its only alias starts 2025-08-20), so it gets only an unresolved row.
  - **S3** effective **2025-09-01** (Monday), no declared publication → `known_at 2025-09-02T03:00:00Z` (`effective_date_next_day`). Members ZZAA3 4,001, ZZCC3 2,500, ZZEE3 2,000, ZZFF3 1,501 (Σ 10,002). ZZEE3 → `H68` has `identity_known_at 2025-08-20T12:00:00Z`; ZZFF3 → `J73` has `2025-08-25T12:00:00Z`.
  - A `Preview` of S3 is stored and never builds intervals or counts as a rebalance.
- **Interval history.** Generation 1 holds rows 1–8. Generation 2 (`ingested_at 2025-10-01T13:00:00Z`) holds rows 1–13, and its rows 1–8 are identical to generation 1's.

  | # | Event `t` | Row (`index_membership_pit`) |
  |---|---|---|
  | 1–4 | `2025-01-07T03:00:00Z` | `B16`, `D30`, `F44`, `G51` `[2025-01-06, open)`, `open_continuity = left_censored` |
  | 5 | `2025-05-03T03:00:00Z` | `G51 [2025-01-06, 2025-05-05)`, `close_continuity = uncertain` (S2 incomplete at `t`) |
  | 6 | `2025-09-02T03:00:00Z` | `D30 [2025-01-06, 2025-09-01)`, `close_continuity = uncertain` |
  | 7 | `2025-09-02T03:00:00Z` | `H68 [2025-09-01, open)`, `open_continuity = uncertain`, `identity_known_at 2025-08-20T12:00:00Z` |
  | 8 | `2025-09-02T03:00:00Z` | `J73 [2025-09-01, open)`, `open_continuity = uncertain`, `identity_known_at 2025-08-25T12:00:00Z` |
  | 9 | `2025-10-01T12:00:00Z` | `G51 [2025-01-06, 2025-05-05)`, `close_continuity = certain` (`known_at 2025-05-03T03:00:00Z`, `identity_known_at 2025-10-01T12:00:00Z`) |
  | 10 | `2025-10-01T12:00:00Z` | `H68 [2025-05-05, open)`, `open_continuity = certain` (`known_at 2025-05-03T03:00:00Z`, `identity_known_at 2025-10-01T12:00:00Z`) |
  | 11 | `2025-10-01T12:00:00Z` | `H68 [2025-09-01, open)`, `retracted = true` |
  | 12 | `2025-10-01T12:00:00Z` | `D30 [2025-01-06, 2025-09-01)`, `close_continuity = certain` |
  | 13 | `2025-10-01T12:00:00Z` | `J73 [2025-09-01, open)`, `open_continuity = certain` |

- **`members_at` in generation 1** (generation 2 gives the same answers at these `as_of`):

  | Call | Result |
  |---|---|
  | `members_at(IBOV, 2025-03-10, as_of 2025-03-10T21:00:00Z)` | {B16, D30, F44, G51}, `Complete` |
  | `members_at(…, 2025-05-04, as_of 2025-05-04T15:00:00Z)` | Governed by S1, `Complete`. May has S2, which is known at `as_of`. |
  | `members_at(…, 2025-06-10, as_of 2025-06-10T21:00:00Z, RequireComplete)` | `Err(IncompleteSnapshot { reasons: [UnresolvedMembers { 1, 1000 }] })` |
  | the same with `AllowIncomplete` | {B16, D30, F44} |
  | `members_at(…, 2025-09-02, as_of 2025-08-31T21:00:00Z, AllowIncomplete)` | Governed by S2 (S3 is not yet known), reasons `[UnresolvedMembers { 1, 1000 }, MissingExpectedRebalance { (2025, 9) }]` |

- **Reads at three instants.**
  - *`as_of 2025-05-02T15:00:00Z`:* `G51` is still open, because its close row is not yet known. Its later removal does not leak backwards.
  - *`as_of 2025-09-05T21:00:00Z`, generation 2:* `H68 [2025-09-01, open)`, exactly as in generation 1. The identity learned on 2025-10-01 neither hides nor reveals anything.
  - *`as_of 2025-10-02T21:00:00Z`, generation 2:*
    - Exactly one `H68` interval exists, `[2025-05-05, open)`.
    - `G51`'s close, `D30`'s close and `J73`'s open are `certain`.
    - `members_at(…, 2025-06-10, as_of 2025-10-02T21:00:00Z)` → {B16, D30, F44, H68}, `Complete`.
  - *Same `as_of` with `ingested_before = 2025-09-30T00:00:00Z`:* generation 1 is reproduced, with `H68 [2025-09-01, open)` and the `uncertain` labels.
- **Missing rebalance:** with S2 deleted from the store, `members_at(…, 2025-06-10, as_of 2025-06-10T21:00:00Z, AllowIncomplete)` → governed by S1, `[MissingExpectedRebalance { (2025, 5) }]`.
- **Reverted close:** a variant fixture replaces ZZEE3 in S2 with the code `ZZDD11`, which has no alias until Rosetta maps `ZZDD11 → BBGSYNTH0G51` (`valid_from 2025-04-28`, `known_at 2025-10-01T12:00:00Z`). Generation 1 closes `G51` at S2. In generation 2, `G51` is closed at every `as_of ∈ [2025-05-03T03:00:00Z, 2025-10-01T12:00:00Z)` and open from `2025-10-01T12:00:00Z` on: a later row under the same key `(IBOV, G51, 2025-01-06)` with `valid_to = NULL`.
- **Frozen snapshot knowledge (§4.7.3, V8).** A variant generation 2 (`ingested_at 2025-10-01T13:00:00Z`) re-imports the S1 file with `declared_publication 2025-01-09`, which would give `known_at 2025-01-10T03:00:00Z`. `normalize_index_generation` returns `Err(SnapshotFrozenFieldChanged { snapshot_id: S1, field: "declared_publication" })` and no batch. The store keeps generation 1 only, and `members_at(IBOV, 2025-01-08, as_of 2025-01-08T12:00:00Z)` returns generation 1's S1 answer. The same holds for a changed `kind` or `effective_date` (field `kind`, `effective_date`). Re-importing S1 unchanged in generation 2 keeps `known_at 2025-01-07T03:00:00Z`, byte-identical in both generations.

**E7 — listing universe.**
- **Fixture.**
  - ALFA: cadastro registration from 2005-03-01, active. FCA 2023 v1 (`DT_RECEB 2023-05-31` → `known_at 2023-06-01T03:00:00Z`) lists ON `ZZAA3`, segment `Novo Mercado`, trading from 2010-07-01, open.
  - DELTA: cadastro registration 2001-01-02, cancelled 2019-12-20. It has no FCA row inside the horizon.
  - Captures: the FCA 2023 archive is first captured at `2023-06-01T01:00:00Z` (capture convention, the evening of ALFA's `DT_RECEB`), so its row keeps `known_at 2023-06-01T03:00:00Z`. On 2025-10-06 the single writer (§4.3.3) captures, one minute apart, the cadastro (`12:00:00Z`, first capture), FCA 2021 (`12:01:00Z`), FCA 2022 (`12:02:00Z`), FCA 2023 again with identical bytes (`12:03:00Z`; skipped: only its capture-log row is written, §4.10), FCA 2024 (`12:04:00Z`) and FCA 2025 (`12:05:00Z`). The cadastro rows have basis `capture_time` and `known_at 2025-10-06T12:00:00Z`.
- **Outputs.**

  | Call (`Strict`) | Issuers | Securities | Completeness |
  |---|---|---|---|
  | `br_universe_at(2018-06-01, as_of 2018-06-01T21:00:00Z)` | none | none | `Incomplete { [PreCapture { CvmCadastro }, PreCapture { CvmFca }] }` |
  | `br_universe_at(2024-01-15, as_of 2024-01-15T21:00:00Z)` | none (cadastro not yet captured) | `ZZAA3`/`B16` (FCA row known 2023-06-01, committed by the FCA 2023 capture; identity known 2022-01-03) | `Incomplete { [PreCapture { CvmCadastro }] }` |
  | `br_universe_at(2018-06-01, as_of 2025-10-07T21:00:00Z)` | {ALFA, DELTA} | {B16} | `Incomplete { [SourceHorizon, IssuersWithoutSecurities { 1 }] }` |
  | `br_universe_at(2024-01-15, as_of 2025-10-07T21:00:00Z)` | {ALFA} | {B16} | `Complete` |

### 4.12 Rule S1 and dependencies

- `sentinel-core::fundamentals` uses only `std`, `jiff`, `arrow-*`, `thiserror`, `serde` and the crate's own `entity`, `corporate_actions`, `datahub`, `rosetta` and `bitemporal` (`VintageId`) modules.
- `sentinel-providers::fundamentals_br` depends on core and the providers crate's own `global::cvm`, `global::time` (called, never copied, C10), `http` and `official::clock` modules, never on storage (`tools/check_deps.py` unchanged).
- `sentinel-storage::fundamentals` depends on core only and uses its existing `parquet` (no codec feature), `duckdb`, `arrow-*` and `sha2` dependencies. No new crate, no new dependency, no new feature, no new SQLite migration, no new DataHub topic.

### 4.13 Cross-Spec Needs, future ports and owners

| ID | Owner | Need | Until it lands |
|---|---|---|---|
| **CS-1** | SPEC-0010 owner (hard dependency) | Land the binding A1 rule for CVM `DT_RECEB` in PR #4 (C1). A date-only value maps to the start of `D + 1` in `America/Sao_Paulo`. A `YYYY-MM-DD HH:MM:SS` value is São Paulo wall-clock time via `jiff`, with `.later()` on ambiguity. An RFC 3339 instant with an explicit offset is kept. The A1 vectors, including `2024-03-28 18:30:15` → `2024-03-28T21:30:15Z`, must be in `cvm_dados_abertos_contract`. The `DT_ENTREGA` fallback (C11) must stay date-only (U6); if PF-5 finds a time of day there, SPEC-0010 must map only its date part. Optionally expose the applied branch, and which column supplied `known_at`, as an explicit precision field (§4.2). | The branch is not cut. PR #4 merged as `32d510d` with the A1 branches and vectors. The composed E1 test (the connector on a synthetic ZIP, PF-5) remains pre-flight. SPEC-0029 never edits PR #4. |
| **CS-2** | SPEC-0025 follow-up | A native bitemporal lookup `resolve_on(valid_on, known_by)` and a public BVMF alias iterator on `RosettaIndex`. | `ListingAliasView::from_snapshot` over the public `RosettaSnapshot` (§4.6.3). |
| **CS-3** | SPEC-0026 amendment (**callback/registration owner**) | Host job `fundamentals_br`: a weekly capture of every available DFP/ITR/FCA year archive plus the cadastro, with every capture logged. **Single writer, total order (§4.3.3):** one host job normalizes and commits every CVM capture (all archives and the cadastro), strictly one at a time, in ascending `captured_at` across all sources. Build each `PipelineContext` only after the previous capture has resolved (committed, or failed and abandoned), through committed write-path reads (`as_of = Timestamp::MAX`, §4.10), and stamp its `ingested_at` then. **`captured_at`:** take it only from `fetch_cvm_capture` / `fetch_cadastro`, which read the injected `Clock` after the complete body has been returned (§4.2); never at job start or before the request. A restatement updates the archive of its reference year; an archive whose SHA-256 equals that of the **most recent committed** capture of the same `(source, year)` writes only its capture-log row (§4.10), while a match with an earlier capture is normalized in full. Run `normalize_*` in `spawn_blocking`. Write each CVM capture's batches in the frozen order of §4.10; right before the `cvm_capture_log` row (the capture commit), re-read the latest committed capture and call `check_capture_commit`; on `CaptureContextStale`, write no commit row and abandon the capture. On a failed write, write nothing more for that capture except, best effort, `output.failed_capture_log`. Retry it only immediately, before any other capture is normalized, with byte-identical content and `retry_of` = that failed row's `archive_sha256`; with no failed row, re-fetch as a new capture. Never retry a failed capture once a later capture has started, and never retry a cadastro capture. On `Err`, write `failed_capture_log()` alone when present. Forward `entity_identifiers` to `link_entity_identifiers`. Resolve `unresolved` through `RosettaService` and re-run. Write through `FundamentalsStore::write`. **Index generations** run in their own single-writer queue (§4.7.3): one generation of an index at a time, in the order members → intervals → the single `index_snapshots` file last (the atomic commit); after a failed write, retry the generation (same number, new `ingested_at`) before building any other generation, since readers keep serving the last published one. Pass the latest published generation's snapshots as `prior_snapshots`, and keep each imported file's declared publication date and force flag unchanged (a change is rejected as `SnapshotFrozenFieldChanged`). Emit `HostEvent::DataReady` per dataset. Keep an import store of every B3 portfolio file (path, index, kind, effective date, optional publication date, `force_declared_publication`) for generation rebuilds, and accept manual imports from the desktop. | Library and tests only; datasets are produced by test wiring. |
| **CS-4** | SPEC-0015 amendment | Accept the superset schemas. Add issuer literals `CNPJ:<14>` mapped to `(issuer_scheme, issuer_id)` while `open_data_id` is null. Map `quality`/`approx` and `NotVisible { coverage }` into `_quality`. `members()` raises `UniverseIncomplete` unless `allow_incomplete = true`. Add the universe `BR:LISTED` over `br_listing_pit` with the Strict identity rule. Add an LTM parity test with `ttm_at`, including `stale`. | SPEC-0015 keeps `DatasetUnavailable` for these fields. |
| **CS-5** | SPEC-0021/0022/0024 | Read `IDX.IBOV`/`members()` from `index_membership_pit` + `index_snapshots` + `index_snapshot_members` when present, and show the incomplete state. `mkt.heatmap` `shares_out` comes from `shares_effective_at`, with `class_figi` from the Strict universe. | DEMO fixtures. |
| **CS-6** | SPEC-0014 | Drop `redistributable = false` rows (`index_snapshots`, `index_snapshot_members`) from every export; show `CVM_ATTRIBUTION` next to CVM-derived rows. | Not exported. |
| **CS-7** | Architect | PF-1..PF-5. After merge, update the ledger: datasets have writers; the SPEC-0015 "no writer yet" note is closed for these three datasets, plus seven new datasets. | — |
| **CS-8** | Human owner | ODbL share-alike posture for derived datasets before any public release (ledger: private and non-commercial now). | Private use only. |
| **CS-9** | SPEC-0028 owner + Architect (ledger) | Record the vocabulary boundary. SPEC-0028's `KnownAtBasis { Official, Fetch }` (X-02 moves it into core) and SPEC-0029's `FundamentalsKnownAtBasis` are distinct types. The projection table of §4.2 is frozen: inferred and user-declared bases have no projection, and are never mapped to `official`. Decide whether SPEC-0028 adds a non-official variant; adding one needs an amendment here before any projection. When SPEC-0028 M2 publishes the shared `date_known_at(date, tz)` helper, an amendment points the `fundamentals_br::known_at` wrappers (today one-line calls into `global::time`, C10) at it. | SPEC-0029 rows are never exposed as SPEC-0028 vintages. |

**Future ports (not in this Spec):**
- FP-1 FRE free float and capital distribution (future BR fundamentals amendment).
- FP-2 IPE-derived corporate events and splits from B3/CVM notices (P-10 `cvm_events`; SPEC-0004 A-next or a new Spec).
- FP-3 metric maps for bank and insurer plans.
- FP-4 SEC EDGAR `fundamentals_pit` writer (P-09; issuer scheme `sec_cik`; source zone `America/New_York`).
- FP-5 an official B3 index-data connector if B3 licensing allows (SPEC-0021 "B3 reference files" provider).
- FP-6 DCF/valuation (P-37).
- FP-7 factor screens (P-32, SPEC-0015/0017).
- FP-8 breadth/pairs (P-61, SPEC-0021/0022).
- FP-9 non-BRL statement FX conversion (SPEC-0015 `fx.close`).
- **FP-10** reads with a knowledge cutoff later than `as_of`: listing valid-time reconstruction (former Q2), retrospective identity attribution, and pre-capture CVM fundamentals stamped at `source_known_at` (R-K, Q7). These need their own Spec, an explicit storage-AGENTS §5 exception approved by the human owner, a separate API that strategy paths cannot reach, and a `reconstructed` flag on every row.

**Open risks recorded in the handoff:**
- R-A: history before Sentinel's first capture of an archive is not visible at all (rule (a), §4.3.3), and a version dropped before the first capture is unrecoverable (C3). Both are reported as `NotVisible { PreCapture }`. Pre-capture backtests are biased toward missing data, never toward a future value.
- R-B: the five-year FCA horizon limits security-level history (F3).
- R-C: scale inference is empirical (`approx`).
- R-D: B3 portfolio data is user-supplied and non-redistributable.
- R-E: `open_data_id` is null live (SPEC-0025 CS-10).
- R-F: PF-5 literals are unverified until the Architect checks them.
- R-G: PR #4 is merged with A1. Branching still requires the composed E1 verification (CS-1, PF-5).
- R-H: Parquet files are uncompressed (C8), so disk use is higher than with zstd. Adding a codec needs a separate dependency change outside this Spec.
- R-I: a silent revision, and any filing first captured after its connector instant, is known only from the capture that first shows it (§4.3.3). With weekly captures its `known_at` can be up to a week later than CVM's real publication. This is conservative (never early), and the suffixed `vintage_id` keeps a silent revision distinct from the original publication.
- R-J: without a declared publication date, a B3 snapshot is known only from the start of `effective_date + 1` in São Paulo (§4.7.1). No B3 publication rule is cited, so this upper bound is at least one day later than B3's real publication. Members on the effective day itself are governed by the previous snapshot unless the user declares the publication date. Snapshot knowledge is frozen per file across generations, so a declared date must be given at the first import (§4.7.3).
- R-K: rule (a) gives up CVM's `DT_RECEB` as the knowledge time whenever Sentinel captured the content later, because a silent revision before the first capture cannot be detected (store F). A backtest before Sentinel's first capture therefore has no CVM fundamentals. `source_known_at` keeps the connector instant for audit. Using it as a knowledge time needs an explicit D3 exception signed by the human owner and its own Spec (FP-10, Q7).

### 4.14 Merge preconditions

- **To branch:** SPEC-0010 is merged on `main` (PR #4 with its review fixes, the PIT-gap module doc, and the A1 implementation of CS-1). The SPEC-0025 implementation is merged (core `rosetta` types available). SPEC-0003 is merged. PF-1..PF-5 are done. This Spec is `Approved`.
- **To merge:** every §7 criterion PASSes with literal outputs in the handoff; the diff is limited to §2.1; the human stage-gate signs off. SPEC-0015, SPEC-0028 and the SPEC-0026 amendment are **not** merge preconditions (soft consumers). Sibling packages (rates, calendars, news) are not preconditions; they share no file with this diff.

### 4.15 Note: vertical slice 2 reuse (live fundamentals PR1, 2026-12-09)

Vertical slice 2 (live EDGAR and CVM fundamentals in `DES` and `FA`, brief approved by the Tech Lead on 2026-12-09) ships a lean subset ahead of this Spec's own implementation. It reuses the contracts below as written and changes nothing else here.

- **§4.1, extended with `issuer_scheme = 'sec_cik'`.** `sentinel_core::fundamentals::IssuerId` has `SecCik` (10 zero-padded digits) beside `Cnpj`. Issuer rows are keyed by `(issuer_scheme, issuer_id)`, never by a ticker; `IssuerId::parse` accepts canonical values only.
- **§4.2 literals.** `FundamentalsKnownAtBasis` (`sentinel_core::fundamentals::version`) carries the frozen literals and SPEC-0028 projections unchanged. EDGAR rows use `source_instant`; CVM rows use `source_precision_unspecified`, `capture_time` or `capture_floor`.
- **§4.3.3 cases 1-3** (`classify`). Case 1: EDGAR `known_at` = the connector's acceptance-based instant; CVM rule (a), `max(source_known_at, captured_at, floor + 1 ns)`, with the frozen basis order. Case 2: nothing is written. Case 3: `vintage_id = "{id}+{12 hex}"` (`.r{k}`, smallest `k >= 2`), `known_at = max(captured_at, floor + 1 ns)`, a 48-bit prefix collision fails closed. The floor scope is every version of one CVM `(dataset, DT_REFER)`, or the accession for EDGAR. Filing keys: the accession, or `<dfp|itr|fca>:<DT_REFER>:v<VERSAO>`.
- **Not reused:** case 4, `cvm_capture_log` and the commit join, `FirstReported`, coverage labels, and every §4.8 dataset. The slice stores three generic datasets instead (`fundamentals_facts`, `issuer_links`, `company_profiles`, in `sentinel_storage::analytical`), append-only, with `ingested_at` and the §4.9 `row_sha256` encoding. Their timestamps are stored as Int64 epoch nanoseconds and read back as `Timestamp(ns, "UTC")`, and every reader filters `known_at <= as_of` in SQL before any `QUALIFY`.
- When this Spec is implemented, its datasets supersede the slice datasets. The slice files stay readable (append-only); any migration belongs to that implementation.
- **CVM host path (vertical slice 2 PR4b, 2026-12-09).** Facts rows use `taxonomy = 'cvm'`, `concept` = `CD_CONTA`, `concept_label` = `DS_CONTA`, `statement` ∈ {`BPA`, `BPP`, `DRE`, `DFC_MD`, `DFC_MI`}, `consolidation` ∈ {`con`, `ind`}, `fact_source` ∈ {`own_filing`, `comparative`}, `form` ∈ {`DFP`, `ITR`}, unit `BRL` (`BRL/shares` for `3.99.*`, stored unscaled). `filing_content_sha256` hashes the publication's sorted kept rows (statement, consolidation, source, code, description, period, unit, value bits; never `DT_RECEB` or the archive digest). The FCA profile row uses rule (a) with its index `DT_RECEB`; the link row uses the FCA capture instant. Every publication of one capture is classified against the stored ones **plus** those already written earlier in the same job. Divergence kept for the slice: comparative rows are stored and the PR1 statement builder treats them like own-filing rows (latest known wins), so a Q4 or YTD difference may use a later filing's restated comparative (e.g. `4T24` = FY2024 − 9M 2024 from the ITR 2025 comparative, the only 9M 2024 in the default ITR window). §4.4's "comparatives never feed a derivation" applies when this Spec is implemented.

---

## 5. Performance & RAM Budget

Measured by ignored release-mode tests (`perf.rs` / `perf_*` in the storage test), because `benches/**` is protected. Fixtures are synthetic and deterministic (seed `20261207`). Ceilings MUST NOT regress by more than +10% once recorded.

- **Composição-do-capital parse** (50,000 synthetic Windows-1252 rows in a ZIP): median **< 40 ms**, peak **< 16 MB**.
- **Statement normalization** (100,000 `CvmStatementRow` → `AccountFact` + metric map + preservation of `known_at`): median **< 60 ms**, peak **< 64 MB**, streaming (never the full uncompressed CSV in one `String`).
- **Quarter/Q4 derivation and version store** (2,000 issuers × 40 quarters × 12 metrics ≈ 960,000 facts, 10% with 2 versions): **< 400 ms**.
- **Writer** (1,000,000 account-fact rows, uncompressed, including `row_sha256`): **< 2.5 s**, peak **< 256 MB**.
- **Reader** `fundamentals_pit` latest-visible for 5,000 issuers × 12 metrics at one `as_of` (warm, DuckDB `memory_limit = 256 MB`): **p95 < 150 ms**.
- **`members_at`** over 10 years of IBOV-shaped snapshots (30 snapshots × 90 members, 3 generations, identity versions included): **p95 < 20 ms**.
- **`build_interval_history`** for the same set: **< 50 ms**.

---

## 6. Deterministic Verification Commands

Run every command from the worktree root and record literal outputs in `.sentinel/handoff.json`:

```bash
cargo check --workspace --all-targets
cargo clippy --workspace --all-targets -- -D warnings
cargo test -p sentinel-core fundamentals::
cargo test -p sentinel-providers fundamentals_br::
cargo test -p sentinel-providers --test cvm_dados_abertos_contract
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
if grep -rnE 'Compression::(ZSTD|SNAPPY|GZIP|LZ4|LZ4_RAW|BROTLI|LZO)' crates/sentinel-storage/src/fundamentals; then echo CODEC_NOT_COMPILED; exit 1; else echo CODEC_OK; fi
if grep -rnE '\bKnownAtBasis\b' crates/sentinel-core/src/fundamentals crates/sentinel-providers/src/fundamentals_br crates/sentinel-storage/src/fundamentals; then echo BASIS_NAME_CLASH; exit 1; else echo BASIS_NAME_OK; fi
if grep -rnE 'TimeZone::get|to_ambiguous_zoned|\.to_zoned\(' crates/sentinel-providers/src/fundamentals_br crates/sentinel-core/src/fundamentals; then echo LOCAL_TZ_MATH_FOUND; exit 1; else echo TZ_HELPERS_REUSED_OK; fi
if grep -rnE 'vintage_id: *(String|&str)|components: *Vec<String>' crates/sentinel-core/src/fundamentals crates/sentinel-providers/src/fundamentals_br crates/sentinel-storage/src/fundamentals; then echo VINTAGE_STRING_FOUND; exit 1; else echo VINTAGE_TYPE_OK; fi
if grep -rn 'source_known_at' crates/sentinel-storage/src/fundamentals/sql.rs crates/sentinel-storage/src/fundamentals/reader.rs; then echo SOURCE_KNOWN_AT_AS_CUTOFF; exit 1; else echo NO_SOURCE_CUTOFF_OK; fi
if grep -q '".sentinel-tmp-"' crates/sentinel-storage/src/fundamentals/writer.rs && ! grep -n 'NamedTempFile::new_in' crates/sentinel-storage/src/fundamentals/writer.rs; then echo TMP_PREFIX_OK; else echo TMP_PREFIX_MISSING; exit 1; fi
for f in crates/sentinel-providers/src/fundamentals_br/fixtures/*; do case "$(basename "$f")" in synthetic_*) grep -q SINTETICA "$f" || { echo "NOT_SYNTHETIC $f"; exit 1; };; *) echo "BAD_FIXTURE_NAME $f"; exit 1;; esac; done; echo SYNTHETIC_FIXTURES_OK
git checkout -- docs/progress.json docs/history.jsonl docs/progress.html Cargo.lock 2>/dev/null || true
```

---

## 7. Binary Acceptance Criteria

**Knowledge time and identity**
- [ ] E1 composed connector vectors hold exactly through `global::cvm::parse_statement_zip` with `as_of_date = None`: `2024-03-28` → `2024-03-29T03:00:00Z`, `2018-02-10` → `2018-02-11T02:00:00Z`, `2024-03-28 18:30:15` → `2024-03-28T21:30:15Z`, `2024-03-28T00:00:00Z` unchanged. `to_account_fact` keeps each instant with basis `source_precision_unspecified`.
- [ ] E1 `DT_ENTREGA` fallback vectors hold through the connector (`2024-03-28` → `2024-03-29T03:00:00Z`, `2018-02-10` → `2018-02-11T02:00:00Z`). The index-CSV fallback holds for a multi-CSV ZIP whose statement CSV header has neither `DT_RECEB` nor `DT_ENTREGA`/`DATA_ENTREGA`, with an index CSV `DT_RECEB 2024-03-28` for the same `(CNPJ, DT_REFER, VERSAO)` → `2024-03-29T03:00:00Z`. Columns present but empty, and a header with neither column and no index row, each return `Err(FundamentalsBrError::Connector { capture_log: Some(_), .. })` whose `failed_capture_log()` is exactly one `cvm_capture_log` row with `outcome = 'failed'`, with no other batch. No row ever has a `known_at` equal to midnight UTC of its filing date or to a capture time substituted for a missing filing date.
- [ ] E1 case-1 rule (a) vectors hold exactly: `known_at = max(source_known_at, captured_at, floor + 1 ns)`, basis `source_precision_unspecified` whenever `known_at = source_known_at` (first match wins), else `capture_time` when `known_at = captured_at`, else `capture_floor`; `source_known_at` keeps the connector instant; `stats.late_first_captures` counts the late rows. A test asserts that no generated SQL text and no core function reads `source_known_at` as a cutoff, and `NO_SOURCE_CUTOFF_OK` is printed.
- [ ] E1 local wrapper vectors hold, including the 2018-11-04 DST gap (`2018-11-04T03:00:00Z`), and each equals `global::time::date_known_at_in_tz` for the same date. `TZ_HELPERS_REUSED_OK` is printed.
- [ ] E1 snapshot knowledge-time vectors hold for every row of the table: `effective_date_next_day` without a declared date for all three kinds; `user_declared_publication` = `next_day_start_sp(declared)` whenever a date is declared, including a declared date after the effective date (`2025-03-13T03:00:00Z`), a BRST date (`2017-12-30T02:00:00Z`) and the DST gap (`2018-11-04T03:00:00Z`). A declared date more than 31 days before the effective date returns `DeclaredPublicationTooEarly` unless forced; the forced row records `declared_publication_forced = true`; exactly 31 days before is accepted. No code path ignores an accepted declared date or produces a `known_at` on the effective date from inference, and the literal `effective_date_floor` appears nowhere in the code. The São Paulo midnight boundary holds: S1 is invisible at `2025-01-07T00:00:00Z` and `2025-01-07T02:59:59.999999999Z` and visible at `2025-01-07T03:00:00Z`.
- [ ] `FundamentalsKnownAtBasis::as_str`/`parse` round-trip exactly the seven frozen literals of §4.2 (including `capture_floor`), and `spec0028_projection` returns exactly the frozen column (`fetch` for `capture_time` and `capture_floor`; `None` for `effective_date_next_day` and `user_declared_publication`). `BASIS_NAME_OK` is printed.
- [ ] No dataset row has a raw ticker as its sole natural key. A test over every `DatasetSpec.natural_key` asserts that `ticker` appears only in `entity_map`/`br_listing_pit` keys, where `figi` or `issuer_id` is also part of the key, and that `index_snapshot_members` is keyed by `member_ordinal`.
- [ ] `open_data_id` is null in every row written from fixtures with no `OpenDataId` in the Rosetta snapshot (no fabricated id).
- [ ] `ListingAliasView::identity_history` returns, for a ticker whose verified alias has `known_at` after the valid date (C4 case), a single `Resolved` state from that `known_at`. A Strict read before it shows the row as unresolved. Two verified FIGIs at one knowledge instant yield `Ambiguous`. A FIGI correction yields two states, and a Strict read between them returns the first FIGI.
- [ ] Identity tie-breaks and transitions (synthetic, offline; `br_listing_pit` and `index_snapshot_members`, `latest_per_key = true`, each over 100 shuffled row and file orders):
  - *Correction before the fact.* Identity `X` from `t1` and `Y` from `t2`, with `t1 < t2 <= known_at` of the fact: every read at `as_of >= known_at` returns `Y`.
  - *Fact versions before the identity.* One security key with FCA versions `K1 < K2` (`K2` sets `valid_to`) and its first identity state at `t > K2`: at `as_of ∈ [K2, t)` the read returns the `K2` row, unresolved, with `valid_to`; at `as_of >= t` it returns the `K2` row resolved, with `valid_to`; it never returns the `K1` row after `K2`.
  - *Transition to unresolved.* `Resolved(X)` from `t1`, then `Ambiguous` from `t2`: `identity_history` returns both states, both rows carry `identity_known_at` (`t1`, `t2`), and only the fallback row before `t1` has a null `identity_known_at`. Reads return `X` at `as_of ∈ [t1, t2)` and unresolved from `t2`; `build_interval_history` emits rows at event `t2`.
  - All three cases pass the pruning-invariance check below.
- [ ] `entity_map` joins at the alias instant: the `ZZAA3` row of `2022-01-03T12:00:00Z` has null `issuer_scheme`, `issuer_id`, `cvm_code` and `share_class`. Variants: a listing row known before the alias whose identity is known after it gives null listing columns; a listing row and identity both known before the alias fill them. The `entity_map` read at `as_of 2022-06-01T21:00:00Z` passes the pruning-invariance check.
- [ ] `entity_map` tombstones: a variant Rosetta fixture (`ZZDD3` omitted) where ticker `ZZCC3` maps to `BBGSYNTH0F44` from `t1 = 2022-01-03T12:00:00Z` and is corrected to `BBGSYNTH0G51` at `t2 = 2025-10-01T12:00:00Z` (the `F44` alias superseded at `t2` with no successor under its key) yields a tombstone row `(F44, ZZCC3, 2010-07-01)` with `known_at = t2` and `removed = true`. A `latest_per_key` read returns the `F44` row at `as_of ∈ [t1, t2)` and no `F44` row from `t2` on, while the `G51` row appears from `t2`. A close-and-open under one key writes no tombstone. No Parquet file is deleted or rewritten (the file set before the projection is a subset of the set after it), and the reads pass the pruning-invariance check.

**PIT invariance (B1)**
- [ ] For every dataset, every reader and every core function, over the `as_of` grid of E1–E7, the full output is byte-identical after deleting from the store every row with `known_at > as_of` or `identity_known_at > as_of`. The output includes values, `NotVisible` coverage, completeness reasons, `stale`/`approx` flags, continuity labels, unresolved counts and retractions.
- [ ] Every core function that takes `as_of` returns `Err(FutureRowInInput)` when given a row known after `as_of`.

**Fundamentals**
- [ ] E2 stores A, B and C return exactly the listed values and `NotVisible { Captured | PreCapture }` outcomes in both `LatestKnown` and `FirstReported` modes. No test path returns 950 for store B at `2024-06-28T21:00:00Z`. No output field reveals a version that is not visible at `as_of`, and `fundamentals_pit` has no `version_gap` column.
- [ ] DMPL equity columns: a synthetic DMPL line with one `account_code` and period under three `equity_column` values is three rows after deduplication and three rows under a `latest_per_key = true` read of `fundamentals_accounts_pit`. A connector row with an empty (or whitespace-only) `equity_column` is stored with a null `equity_column`.
- [ ] A cross-filing derived row's `known_at_basis` is the basis of its latest input; with a `capture_time` input (silent revision) tied on `known_at` with a `source_precision_unspecified` input, it is `capture_time`, and with a `capture_floor` input tied with a `source_precision_unspecified` input, it is `capture_floor`.
- [ ] A silent revision (same version, different content hash) is written with `silent_revision = true`, `known_at = max(captured_at, floor + 1 ns)`, basis `capture_time` (or `capture_floor` when the floor term wins), `source_vintage_id` = the connector id and `vintage_id = "{source_vintage_id}+{12 hex}"` (`.r{k}` on reuse, with the smallest `k ≥ 2` whose full id is unused); the earlier rows are unchanged. E2 stores D and E hold exactly: every capture's case (including the skipped `2024-10-14` capture), id, `known_at` and basis; the fifth capture `2025-01-06T12:00:00Z` gets `2023-12-31.v2+<h1>.r2`, never `.r3`; the `LatestKnown`/`FirstReported` reads; the six derived Q4 2023 rows with six distinct ids; TTM 935 with the suffixed derived component; and the store E boundary at `2025-03-28T03:00:00Z` with basis `capture_floor`. A forced 12-hex prefix collision (test-only hash override) returns `Err(VintageIdCollision { .. })` whose `failed_capture_log()` is one `outcome = 'failed'` row, and no other batch exists.
- [ ] **Unchanged-archive skip (V2).** In store D, the test asserts that the `2024-11-04T12:00:00Z` archive bytes and `archive_sha256` equal those of the `2024-08-16T01:00:00Z` capture, and that this capture is still classified as case 3 (`2023-12-31.v2+<h1>`, `stats.skipped_unchanged_archive = false`); likewise `2025-01-06T12:00:00Z` versus `2024-08-16T01:00:00Z` (`2023-12-31.v2+<h1>.r2`) and `2024-12-02T12:00:00Z` versus `2024-10-07T12:00:00Z`. Only the `2024-10-14T12:00:00Z` capture, identical to the most recent committed capture, is skipped with exactly one committed capture-log row in its output.
- [ ] **Late first capture and capture order (rule (a), V3/V7).** E2 store B returns `NotVisible { PreCapture }` at `2024-06-28T21:00:00Z` and `2024-09-02T21:00:00Z` and 950 from `2024-10-07T12:00:00Z`. E2 store F returns `NotVisible { PreCapture }` at `2024-09-02T21:00:00Z` and `2024-09-25T21:00:00Z` (never 955, never 950) and 955 from `2024-10-07T12:00:00Z`, with `known_at 2024-10-07T12:00:00Z`, basis `capture_time` and `source_known_at 2024-08-16T03:00:00Z`; the round-3 counter-example fails the look-ahead check. An out-of-order capture returns `CaptureOutOfOrder` with no batch and no capture-log row, also when the later committed capture belongs to another archive or source (the order is global, §4.3.3). No CVM row in any E2–E7 output has `known_at < captured_at`.
- [ ] **Superseded version (case 4, V5).** E2 store G holds exactly: the v1 index row with the case-3 ids, `known_at 2024-08-19T12:00:00Z`, `superseded = true`; no fact, `fundamentals_pit` or share-count row for it; v2 written as case 1 at `2024-08-19T12:00:00Z`; `stats.superseded_version_revisions = 1`; `LatestKnown` returns 950 at every `as_of >= 2024-08-19T12:00:00Z` and never 1,005.
- [ ] **Capture commit (V1/V12).** E2 store H holds: (providers) with a committed context that lacks the failed C2, capture C3 yields `2023-12-31.v2+<h2>` at `known_at 2024-10-14T12:00:00Z`, and an immediate retry of C2 (with `retry_of` = the failed row's `archive_sha256`) yields batches equal to attempt 1's after projecting out `ingested_at`, `row_sha256` and the capture-log row; a retry with other bytes or another `retry_of` returns `CaptureRetryMismatch` with no batch; after C3 commits, a C2 retry returns `CaptureOutOfOrder`. (storage, hand-built batches mirroring store H) no read of any capture-committed dataset, at any `as_of` of `{2024-10-07T12:00:00Z, 2024-10-10T21:00:00Z, 2024-10-14T12:00:00Z, Timestamp::MAX}` and with `latest_per_key` true or false, returns a row with `ingested_at = I1`; `LatestKnown` at `2024-10-10T21:00:00Z` is 950; uniqueness (a)–(c) below holds on every read result. Every `PipelineOutput` of `normalize_cvm_capture` and `normalize_cadastro` orders its batches as §4.10 states, with exactly one `committed` capture-log batch last whose `prev_committed_capture` columns equal `output.prev_committed_capture`, and carries `Some(failed_capture_log)`.
- [ ] **Single writer and interleaving guard (§4.3.3).** E2 store I holds in both commit orders: the stale capture gets `Err(CaptureContextStale { .. })` from `check_capture_commit` and writes no commit row; re-normalizing it gives the unchanged-archive skip (C2 first) or `CaptureOutOfOrder` (C3 first); the revert variant yields `2023-12-31.v2+<h1>`. Uniqueness (a)–(c) below holds on the committed batches of each order and variant, taken separately. `normalize_cadastro` obeys the same `CaptureOutOfOrder` check (a cadastro capture older than the latest committed DFP capture is rejected).
- [ ] **Capture instant (§4.2).** With a scripted transport and a test clock advanced by the transport, `fetch_cvm_capture` and `fetch_cadastro` return a `captured_at` at or after the response-received instant (`2024-10-07T12:07:00Z`), never the request instant (E1).
- [ ] **Vintage uniqueness (D3), split by crate (§4.12).** *Providers* (`fundamentals_br` tests): for `fundamentals_accounts_pit`, `fundamentals_pit`, `share_counts_pit`, `cvm_filing_index_pit` and the FCA rows of `br_listing_pit`, for each store of E2–E5 and E7 separately (stores D–I included), and within stores H and I for each variant or commit order separately, over the union of that history's committed `PipelineOutput.batches` (the exact batches the host writes), a test asserts, grouping `fundamentals_pit` by its natural key plus `dataset` (§4.8) and every other dataset by its natural key: (a) within one natural key, each `vintage_id` has exactly one `known_at` and one `known_at_basis`; (b) within one natural key, rows with different `filing_content_sha256` (where the column exists) never share a `vintage_id`; (c) `cvm_filing_index_pit` has no two rows with the same `(natural key, vintage_id)`; (d) every non-null `vintage_id` and `source_vintage_id` passes `VintageId::new`; (e) on `fundamentals_accounts_pit`, `cvm_filing_index_pit`, `share_counts_pit`, own `fundamentals_pit` rows and same-filing derived `fundamentals_pit` rows (class 2, §4.4: `derived_from` null), `source_vintage_id = vintage_id_from_filing(dt_refer, version)` and `source_known_at` is non-null; on cross-filing derived `fundamentals_pit` rows (class 1: `derived_from` non-null) `vintage_id = derived(<derived_from>)`, `dataset`, `dt_refer`, `version`, `source_vintage_id` and `source_known_at` are null, and `silent_revision` is true iff any input named in `derived_from` has `silent_revision = true`; on FCA `br_listing_pit` rows, exactly one `cvm_filing_index_pit` row with `dataset = 'fca'`, the same issuer and the same `vintage_id` exists and has the same `source_vintage_id`, `known_at` and `silent_revision`; on `cvm_cad` rows the four vintage columns are null. Histories are never pooled: different stores, and the variants or orders of one store, are alternative histories of the same series and may give one `vintage_id` different `known_at` values or contents. The same assertion runs on the round-3 counter-example (a silent revision reusing the connector id) and fails, proving the test detects it. *Storage* (`tests/fundamentals_pit.rs`): on hand-built batches for each of those five datasets, `FundamentalsStore::write` followed by a committed read returns `vintage_id`, `source_vintage_id`, `source_known_at`, `known_at` and `known_at_basis` byte-for-byte as written. `VINTAGE_TYPE_OK` is printed.
- [ ] E3 values hold: Q4 = 290; Q4 2023 has exactly the derived versions 300 and 250, and none from the comparative; TTM is 970, 960, 1,000 and 1,030 with the listed `last_period_end` and `stale = false`; DFC is 120/80/130/170; BETA's `FyFallback` is 2,000 with `stale` false, then true.
- [ ] Cross-filing derived rows exist only for input pairs that were simultaneously `LatestKnown` in commit order (§4.4). Fixture: a DFP capture at `01:00Z` brings FY v2 and an ITR capture at `01:01Z` brings ITR v2, both with `known_at 03:00Z` (captured before the connector instant). Exactly two derived rows have `known_at 03:00Z`: `(FY v2, ITR v1)` written by the DFP capture and `(FY v2, ITR v2)` written by the ITR capture; no `(FY v1, ITR v2)` row exists. `LatestKnown` at `as_of 03:00Z` returns `(FY v2, ITR v2)` (`ingested_at DESC`, which follows commit order) on 100 shuffled input orders, and it is the first row under the frozen `order_by`; with `ingested_before` between the two commits it returns `(FY v2, ITR v1)`. `prior_derived` and `stats.derived_rows` count class-1 rows only; class-2 rows are emitted once, with their publication.
- [ ] The metric map emits no canonical metric for a synthetic bank-plan filing whose `3.01` description differs; its account facts are stored.

**Share counts**
- [ ] The E4 outcomes hold: ALFA `Thousand`/`EpsCrossCheck` with treasury `SameFilingIssued`, BETA `Unit`, GAMA `Thousand`/`Continuity`, DELTA unresolved.
- [ ] The E5 effective shares hold: 980,000,000; 490,000,000 twice; `stale = true`; and the `class_figi = None` case.
- [ ] Every inferred row has `approx = true`.

**Universe and index membership**
- [ ] E6 holds:
  - the 13 interval rows with their event times, continuity labels and retraction;
  - every `members_at` result, including `Err(IncompleteSnapshot)` and the exact reasons of the S3-not-yet-known case;
  - exactly one `H68` interval in generation 2 at `as_of ≥ 2025-10-01T12:00:00Z`;
  - no hiding at `2025-09-05T21:00:00Z`;
  - `ingested_before` reproduction of generation 1;
  - the missing-rebalance case and the reverted-close case.

  A `Preview` never creates an interval or satisfies a rebalance month.
- [ ] **Frozen snapshot knowledge (V8).** The E6 frozen-snapshot vector holds: re-importing S1 with `declared_publication 2025-01-09` (or a changed `kind` or `effective_date`) returns `SnapshotFrozenFieldChanged` with no batch; the generation-1 answer at `as_of 2025-01-08T12:00:00Z` is unchanged; an unchanged re-import keeps S1's `known_at` byte-identical across generations. For every pair of generations in every E6 test store, every common `snapshot_id` has identical `(kind, effective_date, declared_publication, declared_publication_forced, known_at, known_at_basis)` (asserted).
- [ ] No hiding: for every `as_of` in the E6 grid, every attribution visible in generation 1 whose FIGI is unchanged is visible in generation 2.
- [ ] E7 Strict outputs hold exactly, including `PreCapture` reasons and their order.
- [ ] No reader, constructor or public function accepts a knowledge cutoff other than `as_of`. `PitReadQuery` has no such field, and no reconstruction API exists.

**Storage and transport**
- [ ] For every dataset and every reader, the generated SQL contains the bound `known_at <= ?` predicate in every `SELECT`, including the generation CTE. Identity-axis datasets also contain `identity_known_at IS NULL OR identity_known_at <= ?`, generational datasets join on both `ingest_generation` and `ingested_at` of the generation CTE, and capture-committed datasets contain the commit subquery over `cvm_capture_log` with `known_at <= ?`, `outcome = 'committed'` and all four capture-key columns. No SQL text contains `source_known_at`. These are asserted on the SQL text. A look-ahead regression (a fact known one nanosecond after `as_of`, or an identity known one nanosecond after `as_of`) returns zero rows, or an unresolved row, for every dataset.
- [ ] Every `DatasetSpec.order_by` ends with `row_sha256 ASC`, and every column it names exists in the schema. Every `partition` and `date_column` matches the §4.8 table and names an existing `Date32` or timestamp column; `index_snapshot_members.effective_date` equals its snapshot's; a `date_range` query on `cvm_capture_log` cannot be built (all asserted).
- [ ] Generation atomicity (synthetic E6 store, offline):
  - each generation of `index_snapshots` is exactly one file under `year=0`;
  - a simulated failure after the members and intervals of generation 2 and before its snapshot file, with a leftover staging temp file `.sentinel-tmp-*.tmp` in `index_snapshots/`: every read of the three `index_*` datasets over the E6 `as_of` grid is byte-identical to the generation-1-only store;
  - after a retry of generation 2 with a new `ingested_at`, no orphan row of the failed attempt is returned and the E6 generation-2 results hold;
  - with member and interval files but no published snapshot file (or no `index_snapshots/` directory), every read of the three datasets returns `Ok(vec![])`.
- [ ] Writing the same batch twice produces one file (content-addressed no-op); no existing Parquet file is ever opened for writing. Every written file is uncompressed, read back through `parquet` metadata, and `CODEC_OK` is printed. Every staging file the writer creates is named `.sentinel-tmp-*.tmp` (asserted by a test that stops the writer before the rename), and `TMP_PREFIX_OK` is printed.
- [ ] Every `DatasetSpec` schema is a column superset of its SPEC-0015 §4.3 row (asserted for `fundamentals_pit`, `entity_map`, `index_membership_pit`), and reads of >1,000 rows are returned only as Arrow `RecordBatch`/IPC.
- [ ] Reading an absent dataset returns `Ok(vec![])`. A capture-committed dataset with Parquet files but no `cvm_capture_log/*.parquet` file returns `Ok(vec![])`, and a `failed` capture-log row commits nothing.
- [ ] `FundamentalsBrError` has exactly the ten frozen variants of §4.10, `failed_capture_log()` returns `Some` for every error that `normalize_cvm_capture` or `normalize_cadastro` returns after examining a capture and `None` for `CaptureOutOfOrder`, `CaptureRetryMismatch`, `CaptureContextStale` and `DeclaredPublicationTooEarly`, and `PipelineStats` has exactly the frozen fields of §4.10 (asserted by an exhaustive destructuring test).

**Hygiene and boundary**
- [ ] Zero live network calls in every test. `fetch_cvm_capture` and `fetch_cadastro` are tested with a scripted transport through `HttpGateway::with_transport` and an injected test clock, and the `fetch_cadastro` test asserts the `cvm_dados_abertos` provider id on the recorded request.
- [ ] §5 ceilings are met; the perf test outputs are pasted literally.
- [ ] `git diff` of every `Cargo.toml`, `Cargo.lock`, `lib.rs`, `build.rs`, `global/**`, `rosetta/**`, `official/**` and `migrations/**` is empty.
- [ ] Zero `.unwrap()`, `.expect()`, `println!`, `dbg!` or locks held across `.await` in production code (`cargo clippy -- -D warnings` exits `0`).
- [ ] All commands in Section 6 exit with code `0` and their literal outputs are recorded in `.sentinel/handoff.json`. The outputs include `SCOPE_OK`, `NO_GATEWAY_CONSTRUCTION_OK`, `CODEC_OK`, `BASIS_NAME_OK`, `TZ_HELPERS_REUSED_OK`, `VINTAGE_TYPE_OK`, `NO_SOURCE_CUTOFF_OK`, `TMP_PREFIX_OK` and `SYNTHETIC_FIXTURES_OK`, and the handoff also records the open risks R-A..R-K.
- [ ] `git diff --name-only` contains zero files outside Section 2.1.
- [ ] Zero unrelated auto-formatter churn outside lines changed for this Spec.

---

## Open Questions for Human Sign-Off (defaults applied until answered)

- **Q1 — Default version mode.** *Default:* `LatestKnown` (matches SPEC-0015); `FirstReported` is opt-in.
- **Q2 — Listing reconstruction.** *Withdrawn from this Spec (review round 1).* It needs a knowledge cutoff later than `as_of`, which is an explicit breach of `crates/sentinel-storage/AGENTS.md` §5. It is forwarded to FP-10 for its own Spec and sign-off. This Spec is Strict only.
- **Q3 — Index knowledge time without a declared publication date.** *Default (review round 3):* `effective_date_next_day`, the start of `effective_date + 1` in São Paulo (an inference, never projected as official). The former `effective_date_floor` is removed because no B3 publication rule is cited (R-J). Alternatives: require a declared publication date for every import, or a later amendment that cites a B3 rule and adds a floor for `TheoreticalPortfolio` only. A snapshot's declared date is frozen after its first published generation (§4.7.3); a correction path needs an amendment.
- **Q4 — Thresholds.** *Default:* scale tolerance 10%; continuity band [0.5, 2.0]; staleness 200 days (shares and TTM); weight-sum band ±0.5 pp.
- **Q5 — Bank and insurer metric maps.** *Default:* raw account facts only in v1 (FP-3).
- **Q6 — ODbL share-alike for derived datasets.** *Default:* private, non-commercial use only until the license posture is revisited before public release (CS-8).
- **Q7 — Pre-capture CVM history.** *Resolved by the human owner (2026-12-07):* **Strict store now, reconstructed-history mode later.** This Spec keeps rule (a), D3-strict: a CVM publication is known from `max(connector instant, first capture)`, so nothing is visible before Sentinel's first capture (R-K). Pre-capture history is delivered only by FP-10 as a separate, always-labelled `reconstructed` read mode based on `source_known_at`. It is never mixed into the Strict store or reachable from strategy paths. Until FP-10 lands, no reader uses `source_known_at`.
