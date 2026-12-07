# SPEC-0010: Global Market & Official Filings Providers (EODHD, Tiingo, SEC EDGAR & CVM Dados Abertos)

- **Spec ID:** `SPEC-0010`
- **Status:** `Approved (A1)`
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
