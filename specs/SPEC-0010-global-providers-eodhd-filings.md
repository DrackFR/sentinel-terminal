# SPEC-0010: Global Market & Official Filings Providers (EODHD, Tiingo, SEC EDGAR & CVM Dados Abertos)

- **Spec ID:** `SPEC-0010`
- **Status:** `Approved (A2)`
- **Execution Wave:** `Wave 4 (Parallel — 3 Agents)`
- **Model Routing (Implementer):** `Claude Sonnet`
- **Model Routing (Reviewer):** `Codex`
- **Depends On:** `SPEC-0001`, `SPEC-0002`, `SPEC-0004`
- **Target Subsystem(s):** `crates/sentinel-providers/src/global`
- **Branch / Worktree Convention:** `feat/spec-0010-global-providers-eodhd-filings`
- **Architectural References:** `docs/architecture/01-data-architecture-and-sources.md`, `docs/architecture/02-engineering-governance-and-ui.md`, `crates/sentinel-providers/AGENTS.md`

> **Amendment A1 (2026-12-07, Architect — PR #4 gate):**
> 1. **Boundary.** The closed list in §2 now also authorizes `crates/sentinel-providers/tests/{eodhd,tiingo,sec_edgar,cvm_dados_abertos}_contract.rs`. The deviation was approved during PR #4 so that the SPEC-0019 dashboard `verified` signal sees the contract tests that `provider.toml` `contract_tests` points to. The §7 criterion "diff ONLY under `src/global/**`" reads as "ONLY under `src/global/**` plus these four files".
> 2. **`known_at` time-of-day rule (AGENTS.md D3, clarified the same day).** This rule is binding for every connector in this Spec:
>    - **SEC CompanyFacts `filed`** (date only). When the same `accn` appears in Submissions, `known_at` is that filing's acceptance instant, so Submissions and CompanyFacts agree for one accession. Otherwise `known_at` is the start of `filed + 1 day` in `America/New_York`. Midnight UTC of `filed` is forbidden.
>    - **SEC Submissions `acceptanceDateTime`.** A non-empty but unparseable value must not fall back silently to the date. Use the start of `filingDate + 1 day` in `America/New_York`, emit a `tracing::warn!` carrying only the provider and the accession number, and count it in the connector's parse diagnostics.
>    - **CVM `DT_RECEB` / `Data_Entrega`.** A date-only value maps to the start of `D + 1` in `America/Sao_Paulo`. A `YYYY-MM-DD HH:MM:SS` value is `America/Sao_Paulo` wall-clock time (`.later()` on ambiguity), never UTC. Required vectors: `2024-03-28` → `2024-03-29T03:00:00Z`; `2018-02-10` → `2018-02-11T02:00:00Z` (BRST, UTC−2); `2024-03-28 18:30:15` → `2024-03-28T21:30:15Z`.
>    - **EODHD dividend `declarationDate`.** Map it to the start of `D + 1` in the exchange's IANA timezone when the exchange is known, otherwise to `D + 1 12:00Z`.
>    - **CVM `vintage_id`** must identify one filing uniquely within a series: `{DT_REFER}.v{VERSAO}`, or the document id when one exists. `v{VERSAO}` alone repeats across filings. If any code compares `vintage_id` values, the comparison must be numeric-aware (`v10` > `v2`).
>    - **Helper placement.** The helpers stay inside `src/global/**`; `official/common.rs` is SPEC-0028's. SPEC-0028 M2 will consolidate them into one shared `date_known_at(date, tz)` and fix the same midnight-UTC convention in `official/fred_alfred` (ALFRED `realtime_start`).
> 3. **§6 addition.** `cargo test -p sentinel-providers --test eodhd_contract --test tiingo_contract --test sec_edgar_contract --test cvm_dados_abertos_contract` must pass, and the tests above must contain the time-of-day vectors of item 2.
> 4. **Routing note.** This Spec was implemented by Antigravity Gemini 4 Neon and reviewed by Claude Opus 5.5. The Sonnet/Codex routing in the header is historical.

> **Amendment A2 (2026-12-08, Architect — risk R7, SEC EDGAR `known_at` after hours):**
> 1. **Evidence.** EDGAR does not make every accepted filing public at acceptance. Primary SEC sources:
>    - SEC, "Determine the Status of My Filing" (<https://www.sec.gov/page/edgar-how-do-i-determine-status-my-filing>): "Most live submissions that begin transmission after 5:30 p.m. ET" … "will receive a filing date of 6:00 a.m. ET the next business day" and "will not be disseminated by EDGAR until the next business day." The same page lists the exceptions. Forms 3, 4, 5 and 144, POS 462B and the `*MEF` forms sent after 5:30 p.m. and before 10:00 p.m. ET keep that day's filing date and are "disseminated by EDGAR until 10:00 p.m. ET on that date." It also states that EDGAR's hours of operation are 6:00 a.m. to 10:00 p.m. ET, Monday through Friday, except federal holidays.
>    - 17 CFR 232.13(a)(2)–(a)(4) (Reg S-T Rule 13; <https://www.ecfr.gov/current/title-17/chapter-II/part-232/subject-group-ECFRb47776402eba41a/section-232.13>, mirrored at <https://www.law.cornell.edu/cfr/text/17/232.13>). A filing whose transmission begins after 5:30 p.m. ET is "deemed filed as of the next business day." The same-business-day exceptions are: by 10 p.m., Rule 462(b) filings; and Forms 3, 4, 5 and 144, Schedule 14N, and Schedules 13D and 13G.
>    - SEC, "Accessing EDGAR Data" (<https://www.sec.gov/os/accessing-edgar-data>): submissions that begin after 5:30 p.m. ET (10:00 p.m. for Forms 3, 4 and 5) "will be disseminated the next business day, showing up in the following business day's index."
>    - SEC, "Update for Fee-Related EDGAR Filings Submitted after 5:30 p.m. ET", effective 2025-04-14 (<https://www.sec.gov/newsroom/whats-new/fee-related-edgar-filings-update>). These filings are now *accepted* the same evening, but they "continue to receive a filing date that corresponds to the next business day."
>
>    Consequence: for a deferred filing, `acceptanceDateTime` is the evening acceptance, but the filing is not public until the next business day. Neither existing stamp was safe. Submissions used `max(midnight_utc(filingDate), accepted_at)`, which is 19:00 or 20:00 ET the evening before `filingDate`. The CompanyFacts join used the raw acceptance. Both are before dissemination, so both were D3 look-ahead. R7's statement "no look-ahead" was wrong.
> 2. **Rule (binding for Submissions, Form 8-K exhibits and the CompanyFacts join).** For one accession:
>    - **Dissemination floor.** `edgar_floor(filingDate)` is `06:00:00` wall-clock on `filingDate` in `America/New_York`, converted with `jiff` and `.later()`, as for every D3 wall-clock conversion. 06:00 is never in a New York DST gap or fold. This is the SEC's stated filing time for deferred filings and the opening of EDGAR's business day.
>    - **Valid acceptance.** A valid `acceptanceDateTime` is strict-parsed and passes the 7-day lead plausibility check; both rules are unchanged from PR #21. For a valid acceptance, `known_at = max(accepted_at, edgar_floor(filingDate))`.
>      - When EDGAR disseminated at acceptance, the acceptance wins. That covers intraday filings, the 10 p.m. exception forms, and acceptances after `filingDate`.
>      - When EDGAR moved the filing to a later business day, the floor wins.
>      - The rule keys on the `filingDate` that EDGAR assigned, so Sentinel needs no form-type list and no holiday calendar. The 10 p.m. exceptions, weekends, federal holidays and the 2025 fee-related change are all handled by EDGAR's own date.
>    - **Absent, unparseable or implausible acceptance.** `known_at` is the start of `filingDate + 1 day` in `America/New_York`, unchanged from A1. Unparseable and implausible values keep the `tracing::warn!` (provider and accession only) and `malformed_acceptance_count`. An empty value is not counted.
>    - **CompanyFacts join.** The join uses the Submissions `known_at` above, never the raw `accepted_at`. `acceptance_map()` therefore maps `accession_number -> known_at` for every parsed row, before the `as_of` filter. Duplicate accessions still keep the later value. A fact whose `accn` is absent from Submissions keeps the A1 fallback: the start of `filed + 1 day` in `America/New_York`.
>      - Result: Submissions, 8-K exhibits and CompanyFacts carry the identical `known_at` for one accession at every `as_of`. A1 item 2's "agree" wording now holds exactly.
>    - **Removed.** `max(midnight_utc(filingDate), accepted_at)` and every other midnight-UTC form are removed (D3). `SecFilingRecord.accepted_at` keeps the raw acceptance instant as an audit field. It is never used as a `known_at`.
>    - **Residual (accepted).** The SEC gives the deferred filing time as 6:00 a.m. ET but publishes no dissemination SLA. If evidence shows that EDGAR releases the overnight queue materially after 06:00 ET, the floor moves later through a new amendment. It never moves earlier.
> 3. **Required vectors.** Each vector goes in `tests/sec_edgar_contract.rs` or the `submissions.rs` / `companyfacts.rs` unit tests. The raw `acceptanceDateTime` values are EDGAR's ET wall clock with the `.000Z` suffix. December 2026 is EST (UTC−5) and July 2026 is EDT (UTC−4). Every vector also asserts that the joined CompanyFacts `known_at` for the same `accn` equals the Submissions `known_at`. The "PR #21" column is the old value, kept for the record.
>
>    | # | Case | `filingDate` | `acceptanceDateTime` | `known_at` (A2) | PR #21 Submissions / join |
>    |---|---|---|---|---|---|
>    | V1 | Intraday | `2026-12-08` (Tue) | `2026-12-08T16:05:30.000Z` | `2026-12-08T21:05:30Z` | same / same |
>    | V2 | After hours, deferred | `2026-12-09` (Wed) | `2026-12-08T17:45:12.000Z` | `2026-12-09T11:00:00Z` | `2026-12-09T00:00:00Z` / `2026-12-08T22:45:12Z` |
>    | V3 | Weekend | `2026-12-14` (Mon) | `2026-12-11T18:02:00.000Z` (Fri) | `2026-12-14T11:00:00Z` | `2026-12-14T00:00:00Z` / `2026-12-11T23:02:00Z` |
>    | V4 | Holiday + weekend (Fri 2026-07-03 is Independence Day observed) | `2026-07-06` (Mon) | `2026-07-02T18:10:00.000Z` (Thu) | `2026-07-06T10:00:00Z` | `2026-07-06T00:00:00Z` / `2026-07-02T22:10:00Z` |
>    | V5 | 10 p.m. exception (Form 4) | `2026-12-08` | `2026-12-08T21:30:00.000Z` | `2026-12-09T02:30:00Z` | same / same |
>    | V6 | Acceptance after `filingDate` (Rule 13(b), backlog) | `2026-12-07` | `2026-12-08T10:00:00.000Z` | `2026-12-08T15:00:00Z` | same / same |
>    | V7 | Missing acceptance (fallback) | `2026-12-09` | `""` | `2026-12-10T05:00:00Z`, not counted | same / same |
>    | V8 | Unparseable acceptance (fallback) | `2026-12-09` | `2026-12-09T25:00:00` | `2026-12-10T05:00:00Z`, warned and counted | same / same |
>
>    **Visibility boundary.** Use V2 at `as_of = 2026-12-09T10:59:59Z`: the filing is absent from Submissions `filings` and its joined CompanyFacts facts are dropped. At `as_of = 2026-12-09T11:00:00Z` both are visible.
>
>    **Unjoined fact.** For V7's `accn`, a CompanyFacts fact with `filed = 2026-12-09` and no Submissions map gives `2026-12-10T05:00:00Z`.
>
>    **Rewritten vectors.** Existing vectors that asserted the midnight-UTC floor are rewritten to this rule. None is deleted.
> 4. **Who implements it.** One small SPEC-0010 follow-up PR on `fix/spec-0010-edgar-known-at`, inside this Spec's boundary as A1 item 1 extends it.
>    - **Code.** `src/global/sec_edgar/{submissions,mod,companyfacts}.rs` (rule, `acceptance_map`, module docs) and `tests/sec_edgar_contract.rs`. `edgar_floor` lives in `src/global/sec_edgar/submissions.rs` and reuses `global::time::wall_clock_in_tz`.
>    - **Fixtures.** Any new fixture rows go under `src/global/sec_edgar/fixtures/**`.
>    - **Not touched.** No other path, and no new dependency.
>    - **§6 checks.** Add `cargo test -p sentinel-providers --test sec_edgar_contract` and `cargo test -p sentinel-providers --lib global::sec_edgar`. Both must pass with V1–V8 and the boundary checks of item 3.
> 5. **R7 restated (this Spec only; `docs/ledger.json` is left to the ledger owner).** "SEC EDGAR: after-hours filings deferred under Reg S-T Rule 13(a)(2) are not disseminated until `filingDate`. The PR #21 stamps, the `midnight_utc(filingDate)` floor in Submissions and the raw acceptance in the CompanyFacts join, were therefore hours to days early (D3 look-ahead). Decided in SPEC-0010 A2: `known_at = max(accepted_at, 06:00 America/New_York on filingDate)` for both, with the A1 fallbacks unchanged. Open until the SPEC-0010 follow-up PR lands with vectors V1–V8."

---

## 1. Goal

Implement Sentinel's global multi-exchange EOD and official regulatory filings connectors inside `crates/sentinel-providers/src/global/` — covering **EODHD** (Bulk/EOD across 60+ exchanges), **Tiingo** (30+ year US EOD + IEX real-time polling), **SEC EDGAR** (Submissions + XBRL CompanyFacts + 8-K exhibits), and **CVM Dados Abertos** (DFP, ITR, FRE, FCA, IPE ZIP/CSV archives) — each backed by declarative `provider.toml` manifests, canonical entity resolution, raw-vs-adjusted separation, and 100% offline deterministic contract tests.

---

## 2. Scope & Ownership Boundary

The implementing agent is authorized to create or modify **ONLY** files inside `crates/sentinel-providers/src/global/**` within an isolated Git Worktree. This Spec executes in parallel with `SPEC-0008` (`apps/desktop/src/widgets/**`) and `SPEC-0009` (`crates/sentinel-bquant/**`), plugging into `sentinel-providers` automatically via `SPEC-0004`'s `build.rs` conditional `#[cfg(sentinel_has_global)] pub mod global;` hook — requiring **zero** edits to `Cargo.toml` or `src/lib.rs`.

### Authorized Paths (Closed List)
- `crates/sentinel-providers/src/global/**`
  - `crates/sentinel-providers/src/global/mod.rs`
  - `crates/sentinel-providers/src/global/eodhd/**` *(including `provider.toml`)*
  - `crates/sentinel-providers/src/global/tiingo/**` *(including `provider.toml`)*
  - `crates/sentinel-providers/src/global/sec_edgar/**` *(including `provider.toml`)*
  - `crates/sentinel-providers/src/global/cvm/**` *(including `provider.toml`)*
  - `crates/sentinel-providers/src/global/fixtures/**` *(recorded offline JSON/ZIP/CSV contract test fixtures)*

### Protected / Read-Only Paths
- `/AGENTS.md`, `/CLAUDE.md`, `crates/sentinel-providers/AGENTS.md`, `crates/*/AGENTS.md`, `apps/desktop/AGENTS.md`
- `crates/sentinel-providers/Cargo.toml`, `crates/sentinel-providers/build.rs`, `crates/sentinel-providers/src/lib.rs`
- `crates/sentinel-providers/src/rate_limit/**`, `crates/sentinel-providers/src/http/**`, `crates/sentinel-providers/src/official/**`, `crates/sentinel-providers/src/brapi/**`, `crates/sentinel-providers/src/stream/**`
- `Cargo.toml`, `Cargo.lock`, `deny.toml`, `rust-toolchain.toml`
- `crates/sentinel-core/**`, `crates/sentinel-storage/**`, `crates/sentinel-bquant/**`, `apps/desktop/**`, `tools/**`
- `docs/architecture/**`, `docs/progress.json`, `docs/history.jsonl`, `docs/progress.html`
- `specs/**`, `.sentinel/**`

---

## 3. Out of Scope

- Modifying `crates/sentinel-providers/Cargo.toml` or `src/lib.rs` (all required crates — including `sonic-rs`, `zip`, `csv`, `encoding_rs`, `sha2` — and conditional `pub mod global;` are pre-wired by `SPEC-0004`).
- Importing `sentinel-storage` or `sentinel-bquant` into `sentinel-providers` (Rule **S1**).
- PDF OCR / Docling / PaddleOCR-VL-1.6 KPI extraction pipeline (later AI pipeline spec; this Spec only extracts structured XBRL/CSV facts and official filing/exhibit URLs + SHA-256 hashes).
- Real-time WebSocket connectors (`SPEC-0007`) or interactive UI widgets (`SPEC-0008`).
- Bundling or committing licensed personal-tier market data payloads from EODHD or Tiingo into the repository (fixtures MUST contain minimal synthetic/mock schemas only).

---

## 4. Contracts & Types

All 4 connectors MUST implement `sentinel_core::DataProvider` (TET cycle), route every outbound HTTP request through `SPEC-0004`'s `HttpGateway` + `RateLimiter`, normalize vendor tickers/CIKs/CNPJs to canonical `sentinel-core` IDs at ingestion (Rule **D1**), preserve bitemporal filing dates (`known_at`) and raw OHLCV separation (Rule **D3**), redact BYOK keys from URLs and logs (Rule **S5**), and obey Rule **S2** (zero `.unwrap()`, `.expect()`, `println!`, `dbg!`, or locks across `.await`).

### 4.1 EODHD Connector (`src/global/eodhd/` + `provider.toml`)

- `provider.toml`: `id = "eodhd"`, `region = "Global"`, `asset_classes = ["Eq", "Etf", "Idx", "Cur", "Cc"]`, `protocols = ["Rest"]`, `pit_vintages = false`, `byok_required = true`, `commercial_redistribution_allowed = false` *(strict personal/non-commercial BYOK compliance)*.
- Endpoints implemented:
  1. **Bulk EOD API** (`/api/eod-bulk-last-day/{EXCHANGE}?fmt=json&filter=extended`) across 60+ global exchanges with explicit **100 calls/exchange** quota accounting via `ContinuousTokenBucket`.
  2. **Historical Single-Symbol EOD** (`/api/eod/{TICKER}.{EXCHANGE}`) + separate **Splits & Dividends** endpoints (`/api/splits/...`, `/api/div/...`).
- **Rule D3 Guard:** Persists raw `open`/`high`/`low`/`close`/`volume` into `RawOhlcvBar` and maps splits/dividends into separate `CorporateActionEvent` records — NEVER treats EODHD `adjusted_close` as the sole stored price series.
- Redacts `api_token` query parameter from all error messages and `tracing` spans (Rule **S5**).

### 4.2 Tiingo Connector (`src/global/tiingo/` + `provider.toml`)

- `provider.toml`: `id = "tiingo"`, `region = "US"`, `asset_classes = ["Eq", "Etf", "Cur", "Cc"]`, `protocols = ["Rest"]`, `pit_vintages = false`, `byok_required = true`, `commercial_redistribution_allowed = false` *(strict internal/personal BYOK compliance)*.
- Endpoints implemented:
  1. **30+ Year US EOD History** (`/tiingo/daily/{ticker}/prices`) separating raw unadjusted OHLCV (`open`, `high`, `low`, `close`, `volume`) from `divCash` and `splitFactor` events (`CorporateActionEvent`, Rule **D3**).
  2. **IEX Real-Time Quote** (`/iex/{ticker}`) tagged with `FreshnessBadge::Live` (`A`) or `DelayedEod` (`*`) outside market hours (Rule **D5**).
- Configurable Starter-tier rate/quota guard (`50 req/hour`, `1,000 req/day`, and `500 unique symbols/month` budget tracker).
- Sends BYOK key via `Authorization: Token <redacted>` header; zero token logging (Rule **S5**).

### 4.3 SEC EDGAR Connector (`src/global/sec_edgar/` + `provider.toml`)

- `provider.toml`: `id = "sec_edgar"`, `region = "US"`, `asset_classes = ["Eq", "Etf", "Bnd"]`, `protocols = ["Rest", "Xbrl"]`, `pit_vintages = true`, `byok_required = false`, `commercial_redistribution_allowed = true`.
- **Mandatory SEC Compliance:** Requires a non-empty RFC-compliant descriptive `User-Agent` header (`"<AppName> <ContactEmail>"`; rejects blank/default user agents with `ProviderError::InvalidConfig`) and enforces strict **GCRA `<= 10 req/sec`** cap.
- Endpoints implemented:
  1. **Submissions JSON** (`https://data.sec.gov/submissions/CIK{cik10}.json`): normalizes 10-digit zero-padded `SecCik` to canonical entity identity and extracts filing metadata plus **Form 8-K Exhibit 99.1** earnings release URLs (for downstream KPI audit trail).
  2. **CompanyFacts XBRL JSON** (`https://data.sec.gov/api/xbrl/companyfacts/CIK{cik10}.json`): parses US-GAAP / IFRS facts preserving explicit `end` (`observation_date`), `filed` (`known_at`), `accn` (`vintage_id`), and `form` (`10-K`, `10-Q`, `20-F`) so historical fundamental restatements remain strictly point-in-time (Rule **D3**).

### 4.4 CVM Dados Abertos Connector (`src/global/cvm/` + `provider.toml`)

- `provider.toml`: `id = "cvm_dados_abertos"`, `region = "BR"`, `asset_classes = ["Eq", "Bnd"]`, `protocols = ["Rest", "PositionalFile"]`, `pit_vintages = true`, `byok_required = false`, `commercial_redistribution_allowed = true`.
- Streaming ZIP + semicolon-delimited CSV ingestion from `dados.cvm.gov.br` covering:
  - **DFP** (annual statements since 2010), **ITR** (quarterly since 2011), **FRE**, **FCA**, and **IPE** (earnings releases, fatos relevantes, presentations — e.g., Smart Fit `SMFT3` links for downstream XLSX/Docling pipeline).
- **Mandatory Normalization & Integrity Guards:**
  - Decodes official CVM **ISO-8859-1 / Windows-1252** CSV streams cleanly to UTF-8 via `encoding_rs` without full-archive string buffering.
  - Normalizes Brazilian `CNPJ_CIA` (`Cnpj`) and `CD_CVM` (`CvmCode`) to canonical entity graph IDs at ingestion (Rule **D1**).
  - Preserves filing receipt date (`DT_RECEB` -> `known_at`), period reference (`DT_FIM_EXERC` -> `observation_date`), version (`VERSAO` -> `vintage_id`), and computes **SHA-256** of the raw downloaded ZIP/document for immutable audit provenance (Rules **D3**, **D5**).

> **Note (2026-12-09, vertical slice 2 PR4a — FCA layout).** `src/global/cvm/fca.rs` adds streaming parsers for the FCA archive and the pure B3 ticker → CNPJ link. The layout was read from the real `FCA/DADOS/fca_cia_aberta_{2025,2026}.zip` and `FCA/META/fca_cia_aberta.zip` (the metadata ZIP lives under `META/`, not `DADOS/`). Semicolon CSV, Windows-1252, CRLF, `YYYY-MM-DD` dates; unescaped `"` occur mid-field (even count per row) and are kept verbatim.
> - **Entries.** Ten CSVs: the index `fca_cia_aberta_YYYY.csv` (`CNPJ_CIA;DT_REFER;VERSAO;DENOM_CIA;CD_CVM;CATEG_DOC;ID_DOC;DT_RECEB;LINK_DOC`) and nine sections keyed `CNPJ_Companhia;Data_Referencia;Versao;ID_Documento;Nome_Empresarial;…` (`auditor`, `canal_divulgacao`, `departamento_acionistas`, `dri`, `endereco`, `escriturador`, `geral`, `pais_estrangeiro_negociacao`, `valor_mobiliario`). Only the index, `geral`, `endereco` and `valor_mobiliario` are read; entries are classified by file name, because `dri`, `escriturador` and `departamento_acionistas` also carry address columns.
> - **`valor_mobiliario`.** `Valor_Mobiliario;Sigla_Classe_Acao_Preferencial;Classe_Acao_Preferencial;Codigo_Negociacao;Composicao_BDR_Unit;Mercado;Sigla_Entidade_Administradora;Entidade_Administradora;Data_Inicio_Negociacao;Data_Fim_Negociacao;Segmento;Data_Inicio_Listagem;Data_Fim_Listagem` after the key. It has **no** `CD_CVM` and **no** `DT_RECEB`: the CVM code is joined from the index row of the same `(CNPJ, DT_REFER, VERSAO)` (fallback `geral.Codigo_CVM`), and the receipt date exists only in the index. Values seen: `Mercado` ∈ {`Bolsa`, `Balcão Organizado`, `Balcão Não-Organizado`, blank}; `Sigla_Entidade_Administradora` ∈ {`B3`, blank}; class codes `ONA`, `ONB`, `PNA`, `PNB`, `PNC`, `PNR`, `PNU`; placeholder codes (`N/A`, `NÃO HÁ`, `0000`) exist.
> - **`geral` / `endereco`.** `geral` adds `Codigo_CVM` (zero-padded, e.g. `009512`), `Setor_Atividade`, `Descricao_Atividade`, `Dia_/Mes_Encerramento_Exercicio_Social`, `Pagina_Web` and registration status columns. `endereco` adds `Tipo_Endereco` (`Endereço da Sede`, `Endereço para Correspondência`), `Logradouro;Complemento;Bairro;Cidade;Sigla_UF;Pais;CEP;Caixa_Postal` and contact columns.
> - **Versions.** The index lists several `VERSAO` per issuer; the sections of the real archives keep one version per issuer.
> - **Link rule.** `link_ticker_to_issuer(archive, ticker, as_of_date)`: exactly one CNPJ whose **latest FCA filing** (highest `(Data_Referencia, Versao)` across its index, `geral`, `endereco` and `valor_mobiliario` rows, so a newest filing with no securities rows lists no code) lists the code with `Mercado = Bolsa`, `Sigla_Entidade_Administradora = B3` and a trading window `[Data_Inicio_Negociacao, Data_Fim_Negociacao)` containing `as_of_date`. The end is exclusive because a code closed and reopened on one day (segment change) appears as two rows. Zero or several issuers, or one issuer whose open rows disagree on the class, is an error. Share class: the class code when published, else `ON`/`PN` from `Valor_Mobiliario`, `UNT` for units, `BDR` for BDRs.
> - **D3.** The parser exposes `DT_RECEB` as a date and its connector instant (start of `D + 1` in `America/Sao_Paulo`); the host applies SPEC-0029 rule (a). A parse with a ticker filter keeps every version of each matching issuer.
> - **DFP/ITR literals.** The 2021–2025 DFP and 2025–2026 ITR statement CSVs match `StatementColumns` (`…;GRUPO_DFP;MOEDA;ESCALA_MOEDA;ORDEM_EXERC;[DT_INI_EXERC;]DT_FIM_EXERC;[COLUNA_DF;]CD_CONTA;DS_CONTA;VL_CONTA;ST_CONTA_FIXA`, no `DT_RECEB`, resolved from the index). DFP `CD_CVM` is zero-padded (`009512`).

> **Note (2026-12-09, vertical slice 2 PR4b — host B3 path).** `crates/sentinel-host/src/ingest/fundamentals/cvm.rs` drives this connector for the `fundamentals` dataset of a B3 listing. No connector code changes.
> - **Archives.** FCA of year `Y` (the São Paulo civil year), else `Y-1` when `Y` is not published or no issuer lists the code there; a `Y-1` link is refused when the issuer already filed an FCA in `Y` (its latest filing then no longer lists the code). Then DFP `Y-5..=Y-1` and ITR `Y-1..=Y` (`fundamentals_br_dfp_years = 5`, `fundamentals_br_itr_years = 2`), oldest first, sequentially, one raw archive in memory at a time; an HTTP 404 archive is skipped. Keyless, unmetered, the manifest limiter and breaker; the production transport of this gateway has a 300 s whole-request timeout (ITR archives are about 30 MB).
> - **Parse.** `parse_statement_zip` with the CNPJ filter and no `as_of` filter; BPA, BPP, DRE, DFC_MD/DFC_MI rows, consolidated and individual, `ÚLTIMO` (`own_filing`) and `PENÚLTIMO` (`comparative`). DRA, DVA and DMPL are not stored.
> - **Per-share literal (verified on the real DFP 2024).** The `3.99` "Lucro por Ação" rows and their children are published in R$ per share even when the statement's `ESCALA_MOEDA` is `MIL` (Petrobras 2024 PN: `2.8400000000`). The host stores them unscaled (`VL_CONTA`, unit `BRL/shares`) and every other account as `scaled_value` (unit `BRL`); `CvmStatementRow::scaled_value` must not be used for `3.99.*`.
> - **D3.** `captured_at` is read after each archive body; publications `(dataset, DT_REFER, VERSAO)` are classified with SPEC-0029 rule (a) (`max(connector known_at, captured_at, floor + 1 ns)`), so no stored row is known before Sentinel captured it, and a silent revision gets the `+{12hex}` vintage suffix (SPEC-0029 §4.15 note).

---

## 5. Performance & RAM Budget

- **EODHD Bulk EOD fixture parser (50,000 rows via `sonic-rs`):** **< 60 ms** median, **< 48 MB** peak RAM.
- **SEC EDGAR CompanyFacts XBRL fixture parser (5 MB JSON):** **< 35 ms** median.
- **CVM DFP/ITR ZIP+CSV streaming parser (100,000 Latin-1 rows):** **< 80 ms** median, streaming decompression (**< 32 MB** peak RAM; never loads full uncompressed CSV into a single `String`).
- **Offline determinism:** 100% of contract tests run offline using synthetic/recorded local fixtures and loopback HTTP mocks (zero live network requests in CI).

---

## 6. Deterministic Verification Commands

Run every command from the worktree root and record literal outputs in `.sentinel/handoff.json`:

```bash
cargo check --workspace --all-targets
cargo clippy --workspace --all-targets -- -D warnings
cargo test -p sentinel-providers global::
cargo test --workspace
cargo deny check
python3 tools/check_deps.py
python3 tools/sentinel_progress.py --local
git checkout -- docs/progress.json docs/history.jsonl docs/progress.html Cargo.lock 2>/dev/null || true
```

---

## 7. Binary Acceptance Criteria

- [ ] `crates/sentinel-providers/src/global/mod.rs` is automatically compiled via `SPEC-0004`'s `build.rs` hook with **zero** modifications to `Cargo.toml` or `src/lib.rs`.
- [ ] `python3 tools/check_deps.py` exits `0` proving `sentinel-providers` has zero dependency on `sentinel-storage`, `sentinel-bquant`, or `tauri`.
- [ ] Valid `provider.toml` manifests exist and pass schema validation for all 4 connectors (`eodhd`, `tiingo`, `sec_edgar`, `cvm_dados_abertos`), with `eodhd` and `tiingo` explicitly declaring `commercial_redistribution_allowed = false`.
- [ ] Offline contract tests verify:
  - **EODHD:** Bulk EOD (100-call quota accounting) + single-symbol raw OHLCV separated from splits/dividends + `api_token` redacted from errors/logs.
  - **Tiingo:** 30Y EOD raw OHLCV separated from `divCash`/`splitFactor` + IEX quote freshness badge + 50/h, 1k/day, 500-symbol/month budget guards + redacted `Authorization` header.
  - **SEC EDGAR:** Mandatory descriptive `User-Agent` enforcement, `<= 10 req/s` GCRA cap, 10-digit CIK normalization, XBRL CompanyFacts bitemporal `filed` (`known_at`) vs `end` (`observation_date`) parsing, and 8-K Exhibit 99.1 link extraction.
  - **CVM Dados Abertos:** Streaming ZIP + ISO-8859-1 CSV decoding for DFP/ITR/FRE/FCA/IPE, CNPJ/CVM canonical ID normalization, `DT_RECEB` -> `known_at` bitemporal mapping, and SHA-256 archive hashing.
- [ ] Zero live network calls execute during `cargo test -p sentinel-providers global::`.
- [ ] Zero `.unwrap()`, `.expect()`, `println!`, `dbg!`, or locks held across `.await` in production code (`cargo clippy -- -D warnings` exits `0`).
- [ ] All commands in Section 6 exit with code `0` and literal outputs are recorded in `.sentinel/handoff.json`.
- [ ] `git diff --name-only` contains **ONLY** files under `crates/sentinel-providers/src/global/**`.
- [ ] Zero unrelated auto-formatter churn outside lines changed for this Spec.
