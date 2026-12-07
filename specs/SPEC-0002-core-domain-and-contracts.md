# SPEC-0002: Core Domain Schemas, Bitemporal Model, Entity Graph & 82-Command Registry

- **Spec ID:** `SPEC-0002`
- **Status:** `Draft`
- **Execution Wave:** `Wave 1 (Sequential — Frozen Contracts)`
- **Model Routing (Implementer):** `Codex / Claude Sonnet`
- **Model Routing (Reviewer):** `Claude Opus / Gemini`
- **Depends On:** `SPEC-0001`
- **Target Subsystem(s):** `crates/sentinel-core`
- **Branch / Worktree Convention:** `feat/spec-0002-core-domain-and-contracts`
- **Architectural References:** `docs/architecture/01-data-architecture-and-sources.md`, `docs/architecture/02-engineering-governance-and-ui.md`, `crates/sentinel-core/AGENTS.md`

---

## 1. Goal

Freeze Sentinel's pure, zero-I/O domain foundation inside `crates/sentinel-core` before launching parallel implementation waves: define canonical bitemporal macroeconomic schemas (`observation_date`, `known_at`, `vintage_id`, mandatory `as_of_date`), raw OHLCV bar structs separated from dated corporate action events and deterministic point-in-time adjustment computation, the "Rosetta Stone" entity resolution graph (OpenData.org, OpenFIGI, GLEIF LEI, OpenSanctions), the TET `DataProvider` trait and `provider.toml` manifest schema, canonical DataHub topics/policies/freshness badges, Arrow schemas, and the compile-time validated `#[sentinel_cmd]` macro and 82-command registry + grammar parser.

---

## 2. Scope & Ownership Boundary

The implementing agent is authorized to create or modify **ONLY** the paths listed below inside an isolated Git Worktree. Touching any unlisted file (including `/AGENTS.md`, `/CLAUDE.md`, `crates/sentinel-core/AGENTS.md`, root `Cargo.toml`, `docs/architecture/*`, or sibling crates) is a blocking violation.

### Authorized Paths (Closed List)
- `crates/sentinel-core/Cargo.toml`
- `crates/sentinel-core/sentinel-cmd-macro/**` *(nested proc-macro crate; becomes an implicit workspace member through `sentinel-core`'s path dependency, so root `Cargo.toml` is not modified. It MUST NOT declare its own `[workspace]` table — see Amendment A1)*
- `tools/check_deps.py` *(Amendment A1 — ONLY to register `sentinel-cmd-macro` in the closed S1 map with zero allowed internal deps and the same forbidden external set as `sentinel-core`, plus a matching `--self-test` case)*
- `Cargo.lock` *(Amendment A1 — required: CI runs `--locked`; Wave 1 is single-spec, so there is no lockfile contention)*
- `crates/sentinel-core/src/**`
- `crates/sentinel-core/tests/**`
- `crates/sentinel-core/benches/**`

### Protected / Read-Only Paths
- `/AGENTS.md`, `/CLAUDE.md`, `crates/sentinel-core/AGENTS.md`, `crates/*/AGENTS.md`, `apps/desktop/AGENTS.md`
- `Cargo.toml`, `deny.toml`, `rust-toolchain.toml`
- `crates/sentinel-storage/**`, `crates/sentinel-providers/**`, `crates/sentinel-bquant/**`, `apps/desktop/**`, `tools/**` (except `tools/check_deps.py` as scoped above)
- `docs/architecture/**`, `docs/progress.json`, `docs/history.jsonl`, `docs/progress.html`
- `specs/**`, `.sentinel/**`

> **Amendment A1 (2026-12-07, Architect):** the original text required a nested `[workspace]` table and forbade committing `Cargo.lock`. Both are unworkable. Cargo rejects a nested `[workspace]` root reached through a path dependency (`error: multiple workspace roots found in the same workspace`, reproduced with cargo 1.99.0). The implicit member that results otherwise is rejected by `tools/check_deps.py`'s closed map. CI runs `cargo check --locked`, so an unsynchronized lockfile fails on `main`. The amendment therefore authorizes the two minimal edits listed above.
>
> **Amendment A2 (2026-12-07, Architect) — time crate:** `chrono` is flagged unmaintained by RUSTSEC-2026-0543 (2026-09-14, no patched versions; recommended alternatives `jiff`/`time`), which fails `cargo deny check` (`unmaintained = "workspace"`) for any direct workspace dependency. All frozen contracts therefore use **`jiff` 1.x**: `jiff::civil::Date` replaces `chrono::NaiveDate` and `jiff::Timestamp` (UTC instant) replaces `chrono::DateTime<chrono::Utc>`. `sentinel-core` MUST NOT depend on `chrono` directly (a transitive edge through `arrow-array` is acceptable). `deny.toml` stays unchanged — do not add advisory ignores.
>
> **Amendment A3 (2026-12-07, Architect) — review round 1:** (a) `compute_adjusted_ohlcv` applies an action only when it is both known (`known_at <= as_of_date`) and effective (`ex_date` 00:00:00Z `<= as_of_date`). (b) `macro_pit_arrow_schema()` carries `snapshot_sha256` so SPEC-0003 vintages stay linked to archived snapshots. (c) `Cnpj` accepts the alphanumeric format issued since July 2026 (IN RFB 2.229/2024): 12 characters in `[0-9A-Z]` followed by 2 numeric check digits, mod-11 with weights 2–9 where each character's value is its ASCII code minus 48 (legacy all-digit CNPJs remain valid). Input is accepted only as 14 raw characters or the canonical mask `XX.XXX.XXX/XXXX-XX`; the stored form is 14 uppercase characters. (d) `Lei` positions 19–20 and the `Sedol` check character MUST be digits.
>
> **Worktree Lockfile & Dashboard Hygiene:** Commit `Cargo.lock` changes required by this Spec's dependencies (nothing else). Do NOT commit mutations to `docs/progress.*` from this branch; run verification commands locally, record literal outputs in `.sentinel/handoff.json`, and revert any generated untracked/modified protected files before finalizing the diff.

---

## 3. Out of Scope

- Any database driver (`duckdb`, `rusqlite`), Parquet file I/O, SQLite migrations, or AES-256-GCM vault cryptography (`SPEC-0003`).
- Any HTTP/WebSocket client (`reqwest`, `hyper`, `tokio-tungstenite`), GCRA rate limiter, or vendor connector implementation (`SPEC-0004`, `SPEC-0007`, `SPEC-0010`).
- Any Tauri IPC runtime, `tauri-specta` desktop command handlers, or DataHub Tokio broker implementation (`SPEC-0006`).
- Any WebView UI components, CSS tokens, or widget views (`SPEC-0005`, `SPEC-0008`).
- Any Python worker pool, `uv` process supervisor, or Marimo integration (`SPEC-0009`).

---

## 4. Contracts & Types

All contracts below are **frozen** for Waves 2–4. `sentinel-core` MUST uphold Rule **S1** (zero internal workspace crate dependencies; zero `tauri`, HTTP, WebSocket, or DB driver crates) and Rules **S2, S3, S5, S6, D1–D5**.

### 4.1 Canonical Bitemporal Macroeconomic Model (`src/bitemporal.rs` — Rule D3)

```rust
pub struct SeriesId(String);   // Validated non-empty canonical series key (e.g., "FRED:CPIAUCSL", "BCB:SGS:432")
pub struct VintageId(String);  // Immutable vintage identifier (date or content hash)

#[derive(Debug, Clone, PartialEq)]
pub struct MacroObservation {
    pub series_id: SeriesId,
    pub observation_date: jiff::civil::Date,      // Economic reference period
    pub known_at: jiff::Timestamp,  // Public release timestamp (realtime_start)
    pub realtime_end: Option<jiff::Timestamp>,
    pub vintage_id: VintageId,
    pub value: f64,
    pub is_preliminary: bool,                     // Flags in-progress BCB SGS / flash releases
    pub source_provider: ProviderId,
    pub snapshot_sha256: Option<[u8; 32]>,        // Mandatory for retroactively republished files (e.g. RTN)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PointInTimeQuery {
    pub series_id: SeriesId,
    pub as_of_date: jiff::Timestamp, // Non-optional to prevent silent look-ahead bias
    pub start_observation: Option<jiff::civil::Date>,
    pub end_observation: Option<jiff::civil::Date>,
    pub include_preliminary: bool,
}
```

- **Pure Invariant:** `MacroObservation::is_visible_as_of(&self, as_of: jiff::Timestamp) -> bool` MUST enforce `self.known_at <= as_of && self.realtime_end.map_or(true, |end| as_of < end)`.
- Pure helper `select_pit_series(observations: &[MacroObservation], query: &PointInTimeQuery) -> Vec<&MacroObservation>` deduplicates per `observation_date`, retaining only the latest visible vintage with `known_at <= query.as_of_date`.

### 4.2 Raw OHLCV & Point-in-Time Corporate Actions (`src/ohlcv.rs`, `src/corporate_actions.rs` — Rule D3)

```rust
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RawOhlcvBar {
    pub timestamp_ns: i64,  // UTC epoch nanoseconds (column 1, 8B)
    pub open: f64,          // Raw traded open (column 2, 8B)
    pub high: f64,          // Raw traded high (column 3, 8B)
    pub low: f64,           // Raw traded low (column 4, 8B)
    pub close: f64,         // Raw traded close (column 5, 8B)
    pub volume: f64,        // Raw traded volume in base units (column 6, 8B)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CorporateActionKind {
    Split,
    ReverseSplit,
    Dividend,
    Jcp,
    Bonus,
    Subscription,
    Spinoff,
}

#[derive(Debug, Clone, PartialEq)]
pub struct CorporateActionEvent {
    pub figi: Figi,
    pub kind: CorporateActionKind,
    pub ex_date: jiff::civil::Date,
    pub record_date: Option<jiff::civil::Date>,
    pub pay_date: Option<jiff::civil::Date>,
    pub known_at: jiff::Timestamp,
    pub ratio_numerator: f64,    // e.g., 2.0 for 2:1 split
    pub ratio_denominator: f64,  // e.g., 1.0 for 2:1 split
    pub cash_amount: Option<f64>,
    pub currency: CurrencyCode,
    pub source_provider: ProviderId,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PriceAdjustmentMode {
    Raw,
    SplitAdjusted,
    TotalReturn,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct AdjustmentFactor {
    pub ex_date: jiff::civil::Date,
    pub split_factor: f64,
    pub total_return_factor: f64,
}
```

- **Pure Deterministic Computation:** `pub fn compute_adjusted_ohlcv(raw: &[RawOhlcvBar], actions: &[CorporateActionEvent], mode: PriceAdjustmentMode, as_of_date: jiff::Timestamp) -> Result<Vec<RawOhlcvBar>, CoreError>` MUST:
  1. Ignore any `CorporateActionEvent` that is not both known and effective at `as_of_date`, i.e. skip it when `event.known_at > as_of_date` **or** its `ex_date` (UTC 00:00:00Z) is after `as_of_date` (no look-ahead leakage of announced-but-not-yet-ex actions — Amendment A3).
  2. Never leak cash dividends (`Dividend` / `Jcp`) prior to `ex_date` under `TotalReturn` mode.
  3. Return exact unmutated raw prices when `mode == PriceAdjustmentMode::Raw`.
  4. Never persist vendor pre-adjusted prices as the primary `RawOhlcvBar` schema.

### 4.3 Entity Resolution Graph — "Rosetta Stone" (`src/entity.rs` — Rule D1)

- Strongly typed validated identifiers (no raw `String` keys in domain APIs):
  - `OpenDataId` (OpenData.org canonical entity ID)
  - `Figi` (validated 12-character OpenFIGI format, e.g., `BBG000B9XRY4`)
  - `Lei` (validated 20-character ISO 17442 GLEIF LEI with mod-97 check-digit verification)
  - `Isin`, `Cusip`, `Sedol`, `Cnpj` (14-character mod-11 checksum validated, supporting both legacy numeric and alphanumeric CNPJ per IN RFB 2.229/2024 — Amendment A3), `CvmCode`, `SecCik` (10-digit zero-padded), `ExchangeMic`, `CurrencyCode` (ISO-4217).
- Graph structures:
  - `ResolutionState { DeterministicVerified, Pending, Rejected }` (fuzzy candidates MUST start as `Pending`).
  - `ParentRelationship { KnownParent { parent_lei: Lei, relationship_type: ParentRelationType }, NoReportedParent }` — explicitly modeling that missing GLEIF parent data is NOT proof of corporate independence.
  - `SanctionsFlag` (OpenSanctions compliance marker, PEP/sanctions status + source timestamp).
  - `EntityNode`, `InstrumentNode`, `VendorTickerMapping`, and pure trait `EntityResolver`.

### 4.4 Asset Classes, Freshness Badges, Provenance & DataHub Contracts (`src/datahub.rs`, `src/freshness.rs`, `src/kpi.rs` — Rules S3, S4, D2, D4, D5)

- `AssetClass` (12 exact typed classes): `Eq`, `Etf`, `Idx`, `Cur`, `Cmd`, `Fut`, `Bnd`, `Cc`, `Perp`, `Opt`, `Pm`, `Mac`.
- `FreshnessBadge`: `Live` (`"A"`, `< 60 s`), `DelayedShort` (`"L"`, `1–20 min`), `Stale` (`"S"` / `"STALE"`), `DelayedEod` (`"*"`), with deterministic helper `FreshnessBadge::from_age(age: std::time::Duration, is_eod: bool) -> Self`.
- `ExtractedKpi` & `KpiReviewStatus { AutoExtracted, HumanVerified }` carrying mandatory `source_file_hash: [u8; 32]`, `literal_quote: String`, `page_number: u32`, `document_uri: String`.
- `DataHubTopic`: canonical formatting & parsing for `market:quote:<FIGI>`, `market:book:<FIGI>`, `market:trade:<FIGI>`, `macro:pit:<SERIES>`, `prediction:book:<MARKET_ID>`, `news:stream:<CHANNEL>`, `provider:health:<PROVIDER_ID>`. Rejects raw unnormalized vendor symbols.
- `TopicPolicy { pub coalesce_window_ms: u16, pub ring_capacity: usize, pub drop_oldest: bool }`.
- `MarketTickEnvelope`, `QuoteSnapshot`, `OrderBookDelta`, `DataHubPublisher` trait, and `DataHubSubscriber` trait (pure async/trait signatures; concrete broker lives in `SPEC-0006`).
- **Binary Analytical Transport Guard (Rules S3, D4):**
  - Canonical `arrow_schema::Schema` constructors: `ohlcv_arrow_schema()` (exact 6×8B columns: `timestamp_ns: Int64`, `open/high/low/close/volume: Float64`), `macro_pit_arrow_schema()` (mirrors every `MacroObservation` field, including nullable `snapshot_sha256: FixedSizeBinary(32)` — Amendment A3), `quote_snapshot_arrow_schema()`, `orderbook_delta_arrow_schema()`.
  - Wrapper struct `AnalyticalBatch(arrow_array::RecordBatch)` that deliberately does **NOT** implement `serde::Serialize` / `serde::Deserialize` (enforcing compile-time Rule S3: >1,000-row analytical tables cannot accidentally be serialized to JSON).
  - Pure partition-path helper `parquet_partition_path(root: &Path, asset_class: AssetClass, region: &str, year: i32) -> PathBuf` shared by `sentinel-storage` and `sentinel-providers` without coupling them.

### 4.5 TET `DataProvider` Trait & `provider.toml` Schema (`src/provider.rs`)

- `ProviderId`, `Protocol { Rest, Ws, Sdmx, Xbrl, Dbn, PositionalFile }`, `RateLimitKind { FixedWindow, TokenBucket, SequentialBurstOne, LatencyAdaptive }`.
- `ProviderManifest` struct deserializing `provider.toml` with required fields: `id`, `region`, `asset_classes`, `protocols`, `pit_vintages`, `byok_required`, `commercial_redistribution_allowed`, `rate_limit`, `contract_tests`.
- TET `DataProvider` trait:
  - `fn manifest(&self) -> &ProviderManifest;`
  - `fn transform_query(&self, req: &ProviderRequest) -> Result<Self::VendorQuery, CoreError>;`
  - `async fn extract_raw(&self, query: &Self::VendorQuery) -> Result<Self::RawPayload, CoreError>;`
  - `fn transform_data(&self, raw: Self::RawPayload, resolver: &dyn EntityResolver) -> Result<ProviderOutput, CoreError>;`

### 4.6 `#[sentinel_cmd]` Macro, 82-Command Catalog & Grammar Parser (`sentinel-cmd-macro/`, `src/commands.rs`)

- Attribute proc-macro `#[sentinel_cmd(code = "...", domain = "...", status = "...")]` (re-exported by `sentinel-core`) validating at compile time:
  - `code` is one of the exact 82 canonical codes from `SPEC-0001` §4.4 (`12 + 18 + 10 + 14 + 10 + 10 + 8 = 82`).
  - `domain` matches the command's canonical domain (`CoreNavigation`, `EquitiesFundamentals`, `ChartingQuantStats`, `MarketSurveillanceMacro`, `DerivativesFxCryptoPerps`, `NewsEventsPredictions`, `BQuantAiCockpit`).
  - `status` is one of `Implemented | BackendOnly | Stub | BlockedByKey | Planned`.
- Static array `pub const CANONICAL_COMMANDS: [CommandDescriptor; 82]` with aliases (`OWN`, `DIV`, `GIP5`, `MOV`, `HMAP`, `ECO`, `VOMON`, `FXIP`, `FXG`, `CO`, `PERP`, `CALL`, `PRTU`), domain, asset-class applicability, and default status `Planned`.
- Pure command grammar parser `parse_command_input(input: &str) -> Result<ParsedCommand, CoreError>` supporting:
  - `<SYMBOL> [EXCHANGE] [ASSET_CLASS] <COMMAND> [MODIFIER]` (e.g., `SMFT3 B3 EQ DES`, `NVDA G 5Y`, `BTC PERP HYPE`, `US10Y BND GC`)
  - Global no-ticker commands (`MOST`, `WEI`, `TOP`, `MECO`, `POLY`, `KALSHI`, `HELP`, `ENT`)
  - Dot-commands (`.VOLARB`, `.SMFT_KPI`)
  - AI Copilot queries (`?...`, `/...`).

---

## 5. Performance & RAM Budget

- `compute_adjusted_ohlcv` on 100,000 raw OHLCV bars + 50 dated corporate actions: **< 5.0 ms** p95 (Criterion fixture in `crates/sentinel-core/benches/core_bench.rs`), zero per-bar heap allocations.
- Arrow `RecordBatch` creation from 100,000 `RawOhlcvBar` items (6×8 bytes/row): **< 2.0 ms** median.
- `parse_command_input` latency: **< 10 µs** p95.
- `select_pit_series` over 50,000 bitemporal macro observations: **< 3.0 ms** p95.
- Regression gate: no benchmark metric may regress by more than **`+10%`** against baseline.

---

## 6. Deterministic Verification Commands

Run every command from the worktree root and record literal outputs in `.sentinel/handoff.json`:

```bash
cargo check --workspace --all-targets
cargo clippy --workspace --all-targets -- -D warnings
cargo test -p sentinel-core
cargo test --workspace
cargo bench -p sentinel-core --no-run
cargo deny check
python3 tools/check_deps.py
python3 tools/sentinel_progress.py --local
python3 tools/check_deps.py --self-test
git checkout -- docs/progress.json docs/history.jsonl docs/progress.html 2>/dev/null || true
```

---

## 7. Binary Acceptance Criteria

- [ ] `crates/sentinel-core` compiles with zero internal workspace crate dependencies and zero UI/HTTP/DB dependencies (`python3 tools/check_deps.py` exits `0`).
- [ ] Unit tests prove `MacroObservation::is_visible_as_of` and `select_pit_series` strictly exclude future releases (`known_at > as_of_date`) and never overwrite prior vintages.
- [ ] Unit tests prove `compute_adjusted_ohlcv` yields distinct, exact outputs for `Raw`, `SplitAdjusted`, and `TotalReturn` with zero pre-ex-date dividend leakage and zero post-`as_of_date` action leakage.
- [ ] Unit tests validate `Figi`, `Lei` (ISO 17442 mod-97 checksum), `Cnpj`, `Pending` fuzzy resolution default, and `NoReportedParent` non-independence semantics.
- [ ] Compile-fail / unit test confirms `#[sentinel_cmd]` rejects unknown codes/domains/statuses and registers all `82` unique canonical commands (`12 + 18 + 10 + 14 + 10 + 10 + 8 = 82`).
- [ ] Unit tests verify `parse_command_input` parses symbol/exchange/asset-class/modifier commands, global commands, `.CMD` dot-commands, and `?`/`/` AI prefixes.
- [ ] Static assertion / test confirms `AnalyticalBatch` does not implement `serde::Serialize` and `ohlcv_arrow_schema()` defines exactly 6 columns × 8 bytes/row (48 bytes/row).
- [ ] Criterion benchmark target `crates/sentinel-core/benches/core_bench.rs` builds cleanly and meets Section 5 latency ceilings.
- [ ] All commands in Section 6 exit with code `0` and literal outputs are recorded in `.sentinel/handoff.json`.
- [ ] `git diff --name-only` contains zero files outside Section 2 (`Scope & Ownership Boundary`).
- [ ] Zero unrelated auto-formatter churn outside lines changed for this Spec.
