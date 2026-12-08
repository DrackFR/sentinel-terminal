# SPEC-0003: DuckDB + Parquet Analytical Persistence, SQLite State, AES-256-GCM BYOK Vault & Anti-Look-Ahead Guard

- **Spec ID:** `SPEC-0003`
- **Status:** `Draft`
- **Execution Wave:** `Wave 2 (Parallel — 3 Agents)`
- **Model Routing (Implementer):** `Codex`
- **Model Routing (Reviewer):** `Claude Sonnet`
- **Depends On:** `SPEC-0001`, `SPEC-0002`
- **Target Subsystem(s):** `crates/sentinel-storage`
- **Branch / Worktree Convention:** `feat/spec-0003-storage-duckdb-byok`
- **Architectural References:** `docs/architecture/01-data-architecture-and-sources.md`, `docs/architecture/02-engineering-governance-and-ui.md`, `crates/sentinel-storage/AGENTS.md`

---

## 1. Goal

Implement Sentinel's local persistence engine inside `crates/sentinel-storage`: an in-process DuckDB analytical store over immutable partitioned Apache Parquet files with configurable `memory_limit` and binary Apache Arrow IPC output (>1,000 rows), a SQLite transactional store for local state paired with an **AES-256-GCM** encrypted BYOK credential vault, and a SQL-level point-in-time query guard validated by a mandatory deterministic anti-look-ahead bias test suite modeled on ALFRED macro vintages.

---

## 2. Scope & Ownership Boundary

The implementing agent is authorized to create or modify **ONLY** the paths listed below inside an isolated Git Worktree. This Spec executes in parallel with `SPEC-0004` and `SPEC-0005`; touching any file outside this closed list is a blocking violation.

### Authorized Paths (Closed List)
- `crates/sentinel-storage/Cargo.toml`
- `crates/sentinel-storage/src/**`
- `crates/sentinel-storage/migrations/**`
- `crates/sentinel-storage/tests/**`
- `crates/sentinel-storage/benches/**`

### Protected / Read-Only Paths
- `/AGENTS.md`, `/CLAUDE.md`, `crates/sentinel-storage/AGENTS.md`, `crates/*/AGENTS.md`, `apps/desktop/AGENTS.md`
- `Cargo.toml`, `Cargo.lock`, `deny.toml`, `rust-toolchain.toml`
- `crates/sentinel-core/**`, `crates/sentinel-providers/**`, `crates/sentinel-bquant/**`, `apps/desktop/**`, `tools/**`
- `docs/architecture/**`, `docs/progress.json`, `docs/history.jsonl`, `docs/progress.html`
- `specs/**`, `.sentinel/**`

> **Amendment A1 (2026-12-07, Architect — Wave 2 pre-flight):** (a) Carry over SPEC-0002 A2: every time type is `jiff` 1.x (`jiff::Timestamp`, `jiff::civil::Date`); `sentinel-storage` MUST NOT depend on `chrono` directly (RUSTSEC-2026-0543 fails `cargo deny`). (b) `duckdb` 1.20001.x depends on `arrow ^60`, the same major as `sentinel-core`'s `arrow-array`/`arrow-schema` 60, so DuckDB Arrow results wrap directly into `sentinel_core::AnalyticalBatch` — never introduce a second Arrow major. (c) Every new dependency must pass the unchanged `deny.toml`. (d) The Criterion bench in `benches/storage_bench.rs` must be run for real and its p95/median reported against Section 5.
>
> **Parallel Worktree Hygiene:** Do NOT commit `Cargo.lock` or `docs/progress.*` inside this Wave 2 branch (`SPEC-0003` runs concurrently with `SPEC-0004`). Reconcile lockfile updates centrally on `main` at Wave 2 merge.
>
> **Amendment A2 (2026-12-08, Architect — D3 knowable instant of `raw_ohlcv` bars; cross-reference to SPEC-0006 Amendment A3, follow-up milestone F-D3):** SPEC-0006 A3 owns the rule, the evidence and the acceptance vectors. This block records only the storage contract change, and §4.2 is corrected in place.
> - **Why.** `raw_ohlcv` stored only the label `timestamp_ns`: the bucket start for intraday bars, `00:00:00Z` of the trade date for daily bars. Every query bounded bars by that label (`src/analytical/mod.rs:24-27`), so a bar that opened before `as_of` but closed after it, and a daily bar on its own trade date, were visible with final values. `query_ohlcv_with_macro_pit_arrow` had no bar cutoff (`src/analytical/mod.rs:239-257`).
> - **Physical schema.** Each `raw_ohlcv` Parquet file gains a non-null `known_at_ns` (Int64, UTC epoch ns) column. It holds `sentinel_core::bar_known_at_ns(bar, clock)` (SPEC-0006 A3), and `known_at_ns > timestamp_ns` on every row. The Arrow result schema of every bar query stays exactly `ohlcv_arrow_schema()`: six columns, 48 bytes per row. `known_at_ns` is never returned.
> - **Write.** `write_raw_ohlcv_parquet(figi, asset_class, region, clock: &BarClock, captured_at: jiff::Timestamp, bars)` computes `known_at_ns` per row. The call fails with `StorageError::InvalidInput` and writes nothing in any of these cases:
>   - `bar_known_at_ns` fails, for example a daily stamp that is not `00:00:00Z`, or `interval_secs = 0`;
>   - any row has `known_at_ns > captured_at`, which means a forming bar.
> - **Read.** `query_raw_ohlcv_arrow(figi, start_ns, end_ns, as_of_ns)` adds `AND known_at_ns <= ?` to its SQL. `query_ohlcv_with_macro_pit_arrow` applies `known_at_ns <= query.as_of_date` to bars. `start_ns`/`end_ns` still bound the label. A file without `known_at_ns` fails the query (fail closed). No production file exists on `main` (writers are tests and benches only), so no migration is needed.
> - **Ownership.** SPEC-0006 follow-up F-D3 implements this in `src/analytical/{mod.rs,partitions.rs}`, `tests/analytical.rs` and `benches/storage_bench.rs`. SPEC-0027 (planned) keeps the rest of `crates/sentinel-storage/src/**`; whichever branch merges second rebases.

---

## 3. Out of Scope

- Corporate actions adjustment math, entity matching business rules, or command grammar logic (owned by `sentinel-core`, `SPEC-0002`).
- External HTTP/WebSocket ingestion, vendor parsers, or rate limiting (`SPEC-0004`, `SPEC-0007`, `SPEC-0010`).
- DataHub pub/sub broker, tick-coalescing ring buffer, or Tauri IPC commands (`SPEC-0006`).
- Python `uv` worker pool or Marimo integration (`SPEC-0009`).
- QuestDB remote server deployment (interface hook only if needed; no external server required to run tests).

---

## 4. Contracts & Types

`sentinel-storage` MUST strictly obey Rule **S1** (depends ONLY on `sentinel-core`; zero domain logic, zero HTTP clients, zero Tauri/UI deps), Rule **S2** (all DuckDB/Parquet/SQLite I/O offloaded via `tokio::task::spawn_blocking`; zero locks held across `.await`; zero `.unwrap()`/`.expect()`), Rule **S3/D4** (Arrow IPC for >1,000 rows), Rule **S5** (zero secret leaks or `println!`/`dbg!`), and Rule **D3** (bitemporal & raw OHLCV separation).

### 4.1 Storage Configuration & Exclusive Write Ownership (`src/config.rs`)

```rust
#[derive(Debug, Clone)]
pub struct StorageConfig {
    pub data_root: PathBuf,
    pub duckdb_path: PathBuf,
    pub parquet_root: PathBuf,
    pub sqlite_path: PathBuf,
    pub duckdb_memory_limit_mb: u32, // Default: 256 MB (within 1,500 MB total desktop RAM budget)
    pub duckdb_threads: Option<u16>,
}
```

- Opening `AnalyticalStore` applies `PRAGMA memory_limit='<N>MB';` immediately on initialization and exposes `pub async fn effective_memory_limit_bytes(&self) -> Result<u64, StorageError>` verified in integration tests.
- Production DuckDB + Parquet files are owned exclusively for writes by Rust (`sentinel-storage`). Exposes `pub fn read_only_descriptors(&self) -> ReadOnlyStoragePaths` so `sentinel-bquant` (`SPEC-0009`) can open production files strictly read-only without importing `sentinel-storage` write paths.

### 4.2 Immutable Parquet & DuckDB Analytical Store (`src/analytical/`)

- Partitioned immutable Parquet layout via `sentinel_core::parquet_partition_path` (`asset_class=<ac>/region=<reg>/year=<yyyy>/...parquet`):
  - `write_raw_ohlcv_parquet(figi: &Figi, asset_class: AssetClass, region: &str, clock: &BarClock, captured_at: jiff::Timestamp, bars: &[RawOhlcvBar]) -> Result<PathBuf, StorageError>` (atomic write-to-temp + rename; never overwrites prior immutable snapshots silently). It stores the per-row `known_at_ns` and rejects forming bars (A2; SPEC-0006 A3).
  - `write_corporate_actions_parquet(events: &[CorporateActionEvent]) -> Result<PathBuf, StorageError>`.
  - `write_macro_vintages_parquet(obs: &[MacroObservation]) -> Result<PathBuf, StorageError>` (append-only bitemporal vintages; never updates historical rows in place).
  - `write_immutable_snapshot(dataset_id: &str, payload: &[u8]) -> Result<[u8; 32], StorageError>` (content-addressed SHA-256 archival for retroactively republished datasets like Tesouro Nacional RTN).
  - `write_extracted_kpis_parquet(kpis: &[ExtractedKpi]) -> Result<PathBuf, StorageError>` (preserving `source_file_hash`, `literal_quote`, `page_number`, `review_status`).
- **Arrow IPC Binary Analytical Queries (Rules S3, D4):**
  - `pub async fn query_raw_ohlcv_arrow(&self, figi: &Figi, start_ns: i64, end_ns: i64, as_of_ns: i64) -> Result<AnalyticalBatch, StorageError>`: label range `start_ns..=end_ns`, visibility `known_at_ns <= as_of_ns` (Rule D3, A2)
  - `pub async fn query_macro_pit_arrow(&self, query: &PointInTimeQuery) -> Result<AnalyticalBatch, StorageError>`
  - `pub async fn export_batch_to_arrow_ipc(batch: &AnalyticalBatch) -> Result<Vec<u8>, StorageError>`
  - Every analytical query exceeding **1,000 rows** MUST return `AnalyticalBatch` / Arrow IPC bytes (never JSON).

### 4.3 Deterministic Point-in-Time Guard (`src/pit_guard.rs` — Rule D3)

- Every macro point-in-time query MUST execute through a single parameterized SQL predicate builder that injects:
  ```sql
  WHERE series_id = ?
    AND known_at <= ?
    AND (realtime_end IS NULL OR realtime_end > ?)
  ```
  selecting the latest `known_at` vintage per `observation_date` (`QUALIFY ROW_NUMBER() OVER (PARTITION BY observation_date ORDER BY known_at DESC) = 1`).
- No public DuckDB query method on `macro_pit_vintages` may omit `as_of_date: jiff::Timestamp`.

### 4.4 SQLite Transactional State & AES-256-GCM BYOK Vault (`src/state/`, `src/vault/` — Rule S5)

- SQLite initialized in `WAL` mode with `foreign_keys = ON` and versioned SQL migrations (`migrations/0001_init.sql`):
  - `watchlists` & `watchlist_items` (keyed by canonical `Figi` / `OpenDataId`)
  - `workspace_layouts` (16:9 / 32:9 JSON profiles)
  - `ingestion_jobs` & `provider_entitlements`
  - `byok_vault (provider_id TEXT NOT NULL, key_name TEXT NOT NULL, nonce BLOB NOT NULL, ciphertext BLOB NOT NULL, updated_at TEXT NOT NULL, PRIMARY KEY (provider_id, key_name))`
- **AES-256-GCM Vault Contract (`src/vault/mod.rs`):**
  - `SecretBytes` / `SecretString` wrapper zeroized on drop (`zeroize`) with redacted `Debug` (`"[REDACTED]"`).
  - Master key derived via Argon2id (from user passphrase or injected 32-byte key material) — never persisted in plaintext.
  - Per-entry fresh CSPRNG 96-bit nonce; AES-256-GCM authenticated encryption with AAD = `format!("{provider_id}:{key_name}")` preventing ciphertext swapping across providers.
  - `put_secret(provider_id, key_name, secret)`, `get_secret(provider_id, key_name) -> Result<Option<SecretString>, StorageError>`, `delete_secret(provider_id, key_name)`, `list_secret_metadata() -> Result<Vec<SecretMetadata>, StorageError>` (metadata only, never secret values).

---

## 5. Performance & RAM Budget

- **DuckDB `memory_limit`:** Default `256 MB`, strictly configurable and enforced via DuckDB `PRAGMA memory_limit`.
- **Analytical query p95 (local reproducible Parquet fixture: 100k OHLCV rows + 10k bitemporal macro vintages):**
  - Multi-factor screen + bitemporal macro join: **p95 < 50 ms**.
  - 100,000 OHLCV rows DuckDB -> Arrow `RecordBatch` -> Arrow IPC byte stream: **< 8.33 ms** (design target `~1.83–4.0 ms`).
- **Vault operations (excluding one-time Argon2id KDF):** AES-256-GCM encrypt/decrypt round-trip **< 1.0 ms**.
- **Anti-regression gate:** Criterion benchmarks in `crates/sentinel-storage/benches/storage_bench.rs` MUST NOT regress by more than **`+10%`**.

---

## 6. Deterministic Verification Commands

Run every command from the worktree root and record literal outputs in `.sentinel/handoff.json`:

```bash
cargo check --workspace --all-targets
cargo clippy --workspace --all-targets -- -D warnings
cargo test -p sentinel-storage
cargo test -p sentinel-storage --test lookahead_bias
cargo bench -p sentinel-storage --no-run
cargo deny check
python3 tools/check_deps.py
python3 tools/sentinel_progress.py --local
git checkout -- docs/progress.json docs/history.jsonl docs/progress.html Cargo.lock 2>/dev/null || true
```

---

## 7. Binary Acceptance Criteria

- [ ] `python3 tools/check_deps.py` exits `0` confirming `sentinel-storage` depends ONLY on `sentinel-core` (zero `sentinel-providers`, `sentinel-bquant`, `tauri`, or HTTP crates).
- [ ] Integration test proves DuckDB `PRAGMA memory_limit` is applied and returns the exact configured MB ceiling (e.g., `256 MB` and custom `128 MB`).
- [ ] Integration test writes and reads back partitioned immutable Parquet files (`raw_ohlcv`, `corporate_actions`, `macro_pit_vintages`) and SHA-256 content-addressed snapshots without mutating historical files.
- [ ] **Mandatory ALFRED Anti-Look-Ahead Bias Test (`tests/lookahead_bias.rs`):**
  - Querying January CPI (`observation_date = 2025-01-01`, `known_at = 2025-02-12T13:30:00Z`) with `as_of_date = 2025-01-15T00:00:00Z` returns **0 rows** (fails if future value leaks).
  - Querying revised PAYEMS with `as_of_date` after initial release and before benchmark revision returns **only** the initial-release vintage value, never the later revision.
- [ ] Arrow IPC test confirms a 100,000-row OHLCV query exports valid binary Arrow IPC bytes decodable back to exact 6-column values within Section 5 latency ceiling.
- [ ] Vault test proves AES-256-GCM round-trip, AAD tamper detection (swapping ciphertext between provider rows fails decryption), zero plaintext leakage in raw SQLite file bytes on disk, and `"[REDACTED]"` output in `Debug` / `tracing` logs.
- [ ] All blocking DuckDB/SQLite operations run via `tokio::task::spawn_blocking` with zero `.unwrap()`, `.expect()`, `println!`, `dbg!`, or locks held across `.await` (`cargo clippy -- -D warnings` exits `0`).
- [ ] All commands in Section 6 exit with code `0` and literal outputs are recorded in `.sentinel/handoff.json`.
- [ ] `git diff --name-only` contains zero files outside Section 2 (`Scope & Ownership Boundary`).
- [ ] Zero unrelated auto-formatter churn outside lines changed for this Spec.
