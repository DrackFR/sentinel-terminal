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
- *Amendment A3 extensions (each only inside its milestone's closed boundary in the A3 block):* `apps/desktop/src-tauri/tests/common/app.rs` (call-site hunk), the workspace-root `clippy.toml`, `tools/check_w1_writer.py` and the one `W1_GATE_OK` step in the `guards` job of `.github/workflows/ci.yml`.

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
>
> **Amendment A3 (2026-12-08, Architect — host storage seams SA-1, SA-7, SA-9, requested by SPEC-0026 §4.8 item 3 and SPEC-0014 §4.11; audited against `main` @ `441e81f`):** §4.2 is corrected in place; this block owns the contract, the semantics, the tests and the ownership. **Numbering:** SPEC-0026 §4.8 item 3 reserved "SPEC-0003 Amendment A2" for this bundle, but F-D3 took A2 (`docs/ledger.json` R9), so the bundle is A3. **Sign-off dependency:** A3.1 and A3.2 do not depend on SPEC-0026 A2 or ADR-0001 (both approved by the owner 2026-12-09), and may be implemented now. Rule W1's only production writer is the SPEC-0026 host, which exists only after both are signed off. SA-10 (`llm_audit`) is **not** in A3: it stays a soft SPEC-0026 M2 need with its JSONL fallback. SA-2, SA-3, SA-5, SA-6 and SA-8 stay with SPEC-0014 as written there.
> - **Why.** The SPEC-0026 host must persist vendor bars, and the desktop must keep reading them, while the two run as separate processes:
>   - `AnalyticalStore::open` opens `analytical.duckdb` read-write, which takes DuckDB's exclusive file lock (`src/analytical/mod.rs:41-77`). The desktop holds it for its whole life (`apps/desktop/src-tauri/src/state.rs:25`), so a second process can never open that file.
>   - `raw_ohlcv` records neither the source provider nor the capture instant, so two files holding the same label cannot be told apart. `RAW_BARS` would return both rows (`src/analytical/mod.rs:24-30`).
>   - The read-only `AnalyticalReader` that SPEC-0014 needs has no owner.
> - **A3.1 — SA-7: OHLCV provenance (M1 blocker).**
>   ```rust
>   // src/analytical/writer.rs, re-exported from lib.rs
>   #[derive(Debug, Clone, PartialEq, Eq)]
>   pub struct OhlcvProvenance {
>       pub source_provider: sentinel_core::ProviderId,
>       pub clock: sentinel_core::BarClock,   // A2: the knowable-instant rule of these bars
>       pub captured_at: jiff::Timestamp,     // A2: the instant the vendor response was fully received
>   }
>   ```
>   - *Physical schema.* Every `raw_ohlcv` file written from A3.1 on holds, after the six price columns, `figi` (Utf8), `known_at_ns` (Int64, A2), and two new non-null columns:
>     - `source_provider` (Utf8, the `ProviderId` string);
>     - `captured_at_ns` (Int64, UTC epoch ns of `captured_at`, equal on every row of one file).
>
>     The Arrow result schema of every bar query is still exactly `ohlcv_arrow_schema()` (six columns, 48 bytes per row). None of the four storage columns is ever returned.
>   - *Write rule.* All checks run before any file is created; nothing is written if one fails:
>     - every A2 check (a valid knowable instant under `clock`; `known_at_ns <= captured_at`);
>     - **two bars with the same `timestamp_ns` in one call** fail with `StorageError::InvalidInput("duplicate bar label")`.
>   - *Read rule (dedup).* When a query scans **more than one** file, it keeps exactly one row per `timestamp_ns`:
>     - the row with the **earliest** `captured_at_ns`;
>     - ties are broken by `source_provider` ascending, then by file name ascending. The scan uses `read_parquet(…, hive_partitioning = false, filename = true)`, and the `filename` column is never returned.
>
>     The single-file path needs no window, because the write rule makes labels unique inside a file. It still adds `AND source_provider IS NOT NULL AND captured_at_ns IS NOT NULL` to its predicate, so a single legacy file fails closed just like a multi-file scan. The visibility predicate `known_at_ns <= as_of` applies **before** the dedup, so a row not yet knowable at `as_of` never wins. This applies to `query_raw_ohlcv_arrow`, to the bar side of `query_ohlcv_with_macro_pit_arrow` and to the SA-1 reader.
>
>     ```sql
>     -- multi-file RAW_BARS (exact semantics; spelling may differ)
>     SELECT timestamp_ns, open, high, low, close, volume
>     FROM read_parquet(?, hive_partitioning = false, filename = true)
>     WHERE timestamp_ns BETWEEN ? AND ? AND known_at_ns <= ?
>     QUALIFY row_number() OVER (PARTITION BY timestamp_ns
>                                ORDER BY captured_at_ns, source_provider, filename) = 1
>     ORDER BY timestamp_ns
>     ```
>   - *Why the earliest capture wins (D3).* Raw OHLCV stays non-bitemporal, and vendor revisions of a stored bar stay out of scope (SPEC-0006 A3 "Out of scope"). Of the stored versions of a bar, the earliest capture is the closest to what was knowable. A later re-capture can never replace a value already captured before `as_of`. The SPEC-0026 M1 host also never writes a label already covered (SPEC-0026 A2 §0.5.6), so the dedup is a second line of defence, not the normal path.
>   - *Legacy files.* A `raw_ohlcv` file without `source_provider` or `captured_at_ns` makes every bar query fail (fail closed, like A2's V6). No production file exists, because every writer on `main` is a test or a bench, so no migration is needed. This **supersedes SPEC-0014 §4.11 row SA-7**:
>     - its "`known_at` (first-capture instant)" column is this `captured_at_ns`;
>     - the bar's knowable instant is A2's `known_at_ns`, and that is what `ReadProvenance.known_at_min/max` reports for bars (SA-1 below);
>     - its "legacy files read as `NULL` → `unattributed`" rule is withdrawn.
>
>     SPEC-0014 maps a read error to its fail-closed codes.
> - **A3.1 — SA-9: `ParquetWriter` and the single-writer rule (M1 blocker).**
>   ```rust
>   // src/analytical/writer.rs, re-exported from lib.rs
>   #[derive(Debug, Clone)]
>   pub struct ParquetWriter { /* parquet_root: PathBuf */ }
>
>   #[derive(Debug, Clone, Copy, PartialEq, Eq)]
>   pub struct OhlcvCoverage { pub min_label_ns: i64, pub max_label_ns: i64, pub files: u32 }
>
>   impl ParquetWriter {
>       /// No I/O and no profile check. For tests, benches and `AnalyticalStore`'s delegates.
>       pub fn new(parquet_root: impl Into<std::path::PathBuf>) -> Self;
>       /// The production constructor (the SPEC-0026 host uses only this one). Runs inside
>       /// `spawn_blocking`. Once SPEC-0027 is on `main`, it calls `config.verify_isolation()`
>       /// first (SPEC-0027 A2 owns that one-line hunk), so a dev or test host can never write
>       /// under the production root.
>       pub async fn from_config(config: &StorageConfig) -> Result<Self, StorageError>;
>       pub async fn write_raw_ohlcv(&self, figi: &Figi, asset_class: AssetClass, region: &str,
>           provenance: &OhlcvProvenance, bars: &[RawOhlcvBar]) -> Result<PathBuf, StorageError>;
>       pub async fn write_corporate_actions(&self, events: &[CorporateActionEvent]) -> Result<PathBuf, StorageError>;
>       pub async fn write_macro_vintages(&self, obs: &[MacroObservation]) -> Result<PathBuf, StorageError>;
>       pub async fn write_extracted_kpis(&self, kpis: &[ExtractedKpi]) -> Result<PathBuf, StorageError>;
>       pub async fn write_immutable_snapshot(&self, dataset_id: &str, payload: &[u8]) -> Result<[u8; 32], StorageError>;
>       /// Label range over every `raw_ohlcv` file of `figi` (all asset classes, regions and years),
>       /// read from the Parquet footer statistics of `timestamp_ns` (the column itself when a
>       /// footer has no statistics). `None` when no file exists. Never opens DuckDB.
>       pub async fn ohlcv_coverage(&self, figi: &Figi) -> Result<Option<OhlcvCoverage>, StorageError>;
>   }
>   ```
>   - *Same code path.* Each method runs the existing `partitions::write_*` function inside `spawn_blocking`, including the shared temp-file helper, `persist_noclobber` and the content-hash check. The `AnalyticalStore::write_*` methods become thin delegates to an internal `ParquetWriter`, and `write_raw_ohlcv_parquet` takes `provenance: &OhlcvProvenance` in place of `(clock, captured_at)`. `ParquetWriter` never opens or creates `analytical.duckdb` or `state.sqlite3`, and never deletes, renames or rewrites an existing `.parquet` file.
>   - *Single-writer rule (binding on every consumer).*
>     - **W1 — One analytical writer per data root.** In a production composition, the SPEC-0026 host is the only process that calls a `ParquetWriter` or `AnalyticalStore::write_*` method. The datasets are `raw_ohlcv`, `corporate_actions`, `macro_pit_vintages`, `extracted_kpis` and immutable snapshots. The SPEC-0007 recorder's own `stream_*` datasets stay with the recorder, which also runs in the host. The desktop and `sentinel-mcp` never write analytical data. Enforcement:
>       - **One host per data root.** The host takes an exclusive `try_lock` on `<data_root>/host/host.lock` before it constructs a `ParquetWriter` or opens the vault (SPEC-0026 A2 §0.5.2). A second host exits.
>       - **Only the host constructs the production writer (compiler-enforced).** A3.1 adds a workspace-root `clippy.toml` (a new file, owned by A3.1):
>         ```toml
>         disallowed-methods = [
>           { path = "sentinel_storage::ParquetWriter::new", reason = "SPEC-0003 A3 W1: tests, benches and storage internals only" },
>           { path = "sentinel_storage::ParquetWriter::from_config", reason = "SPEC-0003 A3 W1: the SPEC-0026 host only" },
>           { path = "sentinel_storage::AnalyticalStore::write_raw_ohlcv_parquet", reason = "SPEC-0003 A3 W1" },
>           { path = "sentinel_storage::AnalyticalStore::write_corporate_actions_parquet", reason = "SPEC-0003 A3 W1" },
>           { path = "sentinel_storage::AnalyticalStore::write_macro_vintages_parquet", reason = "SPEC-0003 A3 W1" },
>           { path = "sentinel_storage::AnalyticalStore::write_extracted_kpis_parquet", reason = "SPEC-0003 A3 W1" },
>           { path = "sentinel_storage::AnalyticalStore::write_immutable_snapshot", reason = "SPEC-0003 A3 W1" },
>         ]
>         ```
>         - Clippy resolves paths, so an alias import (`use … ParquetWriter as W`) cannot get past it, and `cargo clippy --workspace --all-targets --locked -- -D warnings`, which CI already runs, makes it an error.
>         - **Allowed call sites.** Each carries `#[allow(clippy::disallowed_methods)]` with a `// SPEC-0003 A3 W1` comment, and there are no others:
>           - storage's own delegates in `crates/sentinel-storage/src/analytical/**`. This site is a folder, not exact lines: the gate allows the attribute anywhere in it, so a new storage wrapper that re-exported writer construction would be caught by review, not by the gate *(issue #90 erratum)*;
>           - in the host, **only** `crates/sentinel-host/src/ingest/storage_writer.rs` (the SPEC-0026 §4.4 module that owns the writer), with exactly one such attribute and exactly one `ParquetWriter::from_config` call;
>           - test and bench code (`tests/**`, `benches/**`, including the desktop's `tests/common/app.rs`).
>         - **Gate `W1_GATE_OK`: a new script `tools/check_w1_writer.py`, owned by A3.1.** It uses the Python 3 standard library only, and has a `--self-test` over synthetic trees, as `tools/check_deps.py` does. It fails on any of these:
>           1. A `clippy.toml` or `.clippy.toml` anywhere but the repo root, or a root `clippy.toml` missing any of the seven paths above. A member file would replace the root one.
>           2. Any `Cargo.toml` (root `[workspace.lints]` included) that mentions `disallowed_methods` / `disallowed-methods`, or that sets the `clippy` groups `all`, `style` or `restriction` to `allow`. `disallowed_methods` is in the `style` group, so such a setting would silence it.
>           3. Outside crate-root test and bench folders, any `allow(` or `expect(` of `warnings`, `clippy::all`, `clippy::style`, `clippy::restriction` or `clippy::disallowed_methods`, except the sites listed above. *(Issue #90 errata.)*
>              - Both `#[…]` and `#![…]` forms are checked. A source-level `allow(warnings)` overrides the command-line `-D warnings`, so it is listed too.
>              - A lint inside a list or a `cfg_attr` matches as well, for example `allow(dead_code, clippy::disallowed_methods)` or `cfg_attr(test, allow(clippy::disallowed_methods))`.
>              - "Crate-root" means a `tests/` or `benches/` folder next to a workspace member's `Cargo.toml`. A production module such as `src/tests/` is not exempt.
>           4. Under `crates/sentinel-host/src`, any occurrence of `ParquetWriter::new`, `AnalyticalStore`, or the five `write_*_parquet` / `write_immutable_snapshot` delegate names. Also any count of `ParquetWriter::from_config` or of `disallowed_methods` other than exactly one, both in `ingest/storage_writer.rs`. This rule is skipped while the host crate does not exist.
>           5. *(Issue #90 erratum.)* A tracked (`git ls-files`) `.cargo/config.toml` or `.cargo/config`, at any depth, that either:
>              - sets `CLIPPY_CONF_DIR` (in `[env]` or anywhere else), which would point clippy at another `clippy.toml`; or
>              - has `rustflags` in any table that name `--cap-lints`, or that name `warnings` or one of the rule 3 lints after `-A`, `--allow`, `-W`, `--warn`, `--force-warn` or `--expect`.
>
>              Untracked local config files are not checked, for example a developer's own `target-dir` file.
>
>           It prints `W1_GATE_OK`. It is in A3.1's §6 commands below, and A3.1 adds it to the `guards` job of `.github/workflows/ci.yml` (one step, under the existing `ci-ok` needs), so every PR runs it.
>         - **Proof that clippy resolves the seven paths (A3.1 handoff; issue #90 erratum).** An unresolved `disallowed-methods` path is only a clippy config warning, and the gate checks the TOML text only. The A3.1 handoff therefore records one literal run on a scratch commit that is never pushed. The scratch adds one call to each of the seven paths in a non-test file of a workspace member. `cargo clippy --workspace --all-targets --locked -- -D warnings` must then fail with seven `disallowed_methods` errors, one per path.
>       - The desktop grep gate `DESKTOP_NO_ANALYTICAL_WRITER_OK` (SPEC-0006 A4) also bans the `AnalyticalStore::write_*` delegates from desktop production code.
>     - **W2 — DuckDB file ownership.** Only the desktop process opens `analytical.duckdb`, through `AnalyticalStore`, until it moves to the SA-1 reader. The host never opens it. `sentinel-mcp` and other readers use the SA-1 `AnalyticalReader`, which never opens it.
>     - **W3 — Visibility without refresh.** No query relies on a persistent DuckDB catalog, view or `ATTACH`. Each query lists its files from disk when it runs (`partitions::paths`) and passes that explicit list to `read_parquet`. A new file appears atomically, through `persist_noclobber` from a temp file in the same folder, and a temp file never matches the `*.parquet` filter.
>       - A file another process commits is therefore visible to the **next** query of an already-open `AnalyticalStore` or `AnalyticalReader`, with no reopen, refresh or re-attach.
>       - A query already running keeps the file list it started with.
>       - Because files are content-addressed and never rewritten, a DuckDB metadata cache keyed by path can never be stale.
>     - **W4 — Immutability.** No writer deletes or rewrites a `.parquet` file, and the SPEC-0027 garbage collector never touches one. On Windows no rename ever targets an open file: every target name is new, and an identical-content collision is the existing idempotent `AlreadyExists` path.
>     - **W5 — SQLite is shared, by table.** `state.sqlite3` is multi-process (WAL, `busy_timeout`), and SPEC-0027 A2 makes its lock shared. Each table has one writing process:
>       - **host:** `byok_vault` and the SPEC-0027 vault tables, `ingestion_jobs`, `provider_entitlements`, the SPEC-0025 `rosetta_*` tables, and `llm_audit` (SA-10);
>       - **desktop:** `watchlists`, `watchlist_items`, `workspace_layouts`;
>       - **`sentinel-mcp`:** `mcp_audit` (SA-8);
>       - **`storage_meta`:** its `vault.*` rows (for example `vault.kdf_floor`) are written by the **vault owner**, the host, during a rekey under the shared lock (SPEC-0027 §4.7). Its `profile` and identity rows, and every migration, belong to the process that holds the exclusive migration lock (SPEC-0027 A2).
>
>       Storage cannot enforce table ownership. Each consumer Spec enforces it with its own gate.
>       - **Transactions.** Every multi-statement write to `state.sqlite3` uses `BEGIN IMMEDIATE`, so a writer never upgrades from a read lock into `SQLITE_BUSY`. **Routine** writes (host bookkeeping: `ingestion_jobs`, entitlements; desktop: watchlists, layouts) commit within 250 ms or 500 rows, whichever comes first, well under the 5 s `busy_timeout`. A bulk routine write is split into such batches.
>         - **Named atomic exceptions**, each one transaction by design and each bounded to **≤ 2 s** of transaction time:
>           - the SPEC-0027 §4.7 vault rekey/upgrade, whose Argon2id derivation and every other CPU-only step run **before** `BEGIN IMMEDIATE`, so the transaction holds only the reseal writes;
>           - the SPEC-0025 Rosetta apply batch (one generation bump, whole-batch rollback);
>           - migrations, which run under the exclusive state lock (SPEC-0027 A2), so no other process waits on them.
>
>           An operation not on this list follows the routine bound. Adding one needs an amendment.
>         - Together these bound how long one process can make the other wait.
> - **A3.1 — `StateStore::fail_unfinished_ingestion_jobs` (SPEC-0026 A2 boot sweep).**
>   ```rust
>   /// Sets `status = new_status` and `updated_at = at` on every `ingestion_jobs` row whose status is
>   /// `queued` or `running`, in one `BEGIN IMMEDIATE` transaction. Returns the number of rows changed.
>   /// `new_status` must match `^failed:[A-Z_]{1,32}$`, else `StorageError::InvalidInput`.
>   pub async fn fail_unfinished_ingestion_jobs(&self, new_status: &str, at: jiff::Timestamp) -> Result<usize, StorageError>;
>   ```
>   - Test `fail_unfinished_marks_only_queued_and_running`: rows in `queued`, `running`, `completed` and `failed:UPSTREAM` become `failed:HOST_RESTARTED`, `failed:HOST_RESTARTED`, unchanged and unchanged. A bad status string is refused, and nothing changes.
>   - No migration is needed, because `status` is already TEXT.
> - **A3.2 — SA-1: `AnalyticalReader` (SPEC-0014 hard pre-flight; not needed by SPEC-0026 M1).**
>   ```rust
>   // src/analytical/reader.rs, re-exported from lib.rs
>   #[derive(Debug, Clone, Copy, PartialEq, Eq)]
>   pub struct ReaderConfig { pub memory_limit_mb: u32, pub threads: u16, pub pool_size: u8 }  // pool_size 1..=8
>
>   #[derive(Debug, Clone, PartialEq, Eq)]
>   pub struct ReadProvenance {
>       pub dataset_fingerprint: [u8; 32],
>       pub file_count: u32,
>       pub providers: Vec<(ProviderId, u64)>,     // rows per source_provider, ascending by id
>       pub known_at_min: Option<jiff::Timestamp>,
>       pub known_at_max: Option<jiff::Timestamp>,
>       pub distinct_vintages: u64,                // macro only; 0 for bars
>   }
>
>   #[derive(Clone)]
>   pub struct AnalyticalReader { /* one in-memory DuckDB database, pool of `pool_size` connections */ }
>
>   impl AnalyticalReader {
>       pub async fn open(paths: &ReadOnlyStoragePaths, cfg: ReaderConfig) -> Result<Self, StorageError>;
>       pub async fn query_raw_ohlcv_arrow(&self, figi: &Figi, start_ns: i64, end_ns: i64, as_of_ns: i64)
>           -> Result<(AnalyticalBatch, ReadProvenance), StorageError>;
>       pub async fn query_macro_pit_arrow(&self, query: &PointInTimeQuery)
>           -> Result<(AnalyticalBatch, ReadProvenance), StorageError>;
>       /// Best effort: interrupts every running query on the pool. An interrupted query returns
>       /// `StorageError::DuckDb`.
>       pub fn interrupt(&self);
>       /// As `AnalyticalStore::effective_memory_limit_bytes` (SPEC-0014 verifies its budget through it).
>       pub async fn effective_memory_limit_bytes(&self) -> Result<u64, StorageError>;
>   }
>   ```
>   - *Open.* `open` opens an **in-memory** DuckDB (`duckdb::Connection::open_in_memory`) inside `spawn_blocking`, and never touches `paths.duckdb_path`. It applies these settings in this order:
>     1. `memory_limit` and `threads`;
>     2. `autoinstall_known_extensions = false` and `autoload_known_extensions = false`;
>     3. `allowed_directories = [parquet_root]`;
>     4. `enable_external_access = false`;
>     5. `lock_configuration = true`.
>
>     It then clones `pool_size` connections from that database. It never creates a directory or a file. A missing `parquet_root` gives empty results, as `AnalyticalStore` does today.
>   - *Same queries.* The SQL constants (`RAW_BARS` with the A2 visibility and the A3.1 dedup, `pit_guard::SELECTION`) and the file listing move into an internal `src/analytical/query.rs` shared by `AnalyticalStore` and `AnalyticalReader`. For the same files and arguments, both return byte-identical Arrow IPC from `export_batch_to_arrow_ipc`.
>   - *Provenance.*
>     - `dataset_fingerprint` is the SHA-256 of the sorted, root-relative, `/`-separated file names scanned, joined by `\n`. It contains no absolute path.
>     - `file_count` counts those files.
>     - `providers`, `known_at_min` and `known_at_max` come from one aggregate query over the **returned** rows: the same files, the same predicate and, for bars, the same dedup. It runs on the same connection (bars: `source_provider` and `known_at_ns`; macro: `source_provider` and `known_at`). So the per-provider counts sum to the returned row count.
>     - `distinct_vintages` counts the `vintage_id`s of the returned macro rows.
>   - *Scope.* No method writes. `AnalyticalStore` keeps its read-write `analytical.duckdb` connection and its query methods, unchanged in result. Moving the desktop to `AnalyticalReader` is optional and belongs to SPEC-0006 A4.
> - **Tests (binding).**
>   - *A3.1, `tests/analytical.rs` and new `tests/host_storage.rs`:*
>     - `provenance_columns_written_but_never_returned`: a written file has the 10 columns of the A3.1 physical schema, and every query returns exactly `ohlcv_arrow_schema()`.
>     - `duplicate_label_in_one_write_is_refused`: nothing is written.
>     - `legacy_file_without_provenance_fails_closed`: for a single legacy file and for a legacy file next to a current one.
>     - `overlapping_files_keep_the_earliest_capture`: provider `a` captured at `t1` and provider `b` captured at `t2 > t1` both write label `L` with different closes. Every query returns one row for `L`, with `a`'s values. At `as_of < known_at(L)`, neither row is returned.
>     - `dedup_respects_visibility`: a file whose rows are not knowable at `as_of` never displaces a knowable one.
>     - `coverage_spans_all_files_of_a_figi`: two years and two regions give the right `min`/`max`/`files`; another FIGI is ignored; `None` when there is no file.
>     - `writer_never_creates_a_duckdb_file`: after every `ParquetWriter` method, no file other than `*.parquet` and snapshot payloads exists under the temp data root.
>     - `committed_file_is_visible_to_an_open_store_without_reopen` (exercises the **cached prepared statement**):
>       1. Write two files for one FIGI.
>       2. Run the multi-file query once on an open `AnalyticalStore`, so its statement is cached by `prepare_cached`.
>       3. Write a third file through a separate `ParquetWriter`, overlapping one label with an earlier `captured_at` than the stored row.
>       4. Query again on the same store.

>       The new labels are present, the overlapped label carries the third file's values (the earliest capture wins), and the store was never reopened.
>     - `writer_in_child_process_while_store_open`: the test binary re-executes itself as a child (`std::env::current_exe`, a test filter and an env flag). The parent holds `AnalyticalStore::open`, and the child writes through `ParquetWriter`. Both succeed with zero lock errors, and the parent's next query returns the child's rows.
>     - The A2 vectors V1–V7 (SPEC-0006 A3) still pass unchanged, apart from the provenance argument at the call sites.
>   - *A3.2, new `tests/analytical_reader.rs`:*
>     - `reader_never_touches_duckdb_path`: no `analytical.duckdb` is created, and an existing one keeps its bytes and mtime.
>     - `reader_matches_store`: byte-identical Arrow IPC on the A2 fixtures and the A3.1 dedup fixture.
>     - `reader_memory_limit_is_applied`: `effective_memory_limit_bytes` returns the configured `memory_limit_mb`, as the §7 store test does.
>     - `reader_configuration_is_locked`: `SET enable_external_access = true` fails after `open`, and `current_setting('lock_configuration')` is `true`.
>     - `reader_and_store_coexist`: both open on one data root at once, with zero lock errors.
>     - `fingerprint_is_order_independent_and_changes_with_a_new_file`.
>     - `provenance_counts_rows_per_provider`.
> - **Budgets.** The §5 benches stay within their gates. On `ohlcv_100k_duckdb_to_arrow_ipc` the single-file path is unchanged, because the dedup runs only for multi-file scans. A new bench `ohlcv_dedup_2x50k` (two overlapping 50k-row files) records its number in the handoff without a gate. A3.2 adds `reader_ohlcv_100k`, whose ceiling is the `< 8.33 ms` of §5.
> - **Ownership and sequencing.** Each milestone is a SPEC-0003 follow-up PR, as F-D3 was. Implementer: Claude Opus 5.5 (high effort). Reviewer: a clean context (A1 routing).
>   - *A3.1, branch `feat/spec-0003-a3-1-host-write-seams`, closed boundary:*
>     - new `crates/sentinel-storage/src/analytical/writer.rs` and `crates/sentinel-storage/tests/host_storage.rs`;
>     - edits in `src/analytical/{mod.rs,partitions.rs}`, `tests/analytical.rs` and the call sites in `benches/storage_bench.rs` (plus the one new bench);
>     - the single `pub use analytical::{…}` hunk in `src/lib.rs`;
>     - the `fail_unfinished_ingestion_jobs` hunk in `src/state/mod.rs` (a shared serialization point with SPEC-0025, SPEC-0014 SA-8 and SPEC-0027 under the SPEC-0027 §2 rule) and its test in `tests/state_vault.rs`;
>     - the call-site hunk in `apps/desktop/src-tauri/tests/common/app.rs` (the `write_raw_ohlcv_parquet` signature, plus its `#[allow(clippy::disallowed_methods)]` line);
>     - the new `tools/check_w1_writer.py` and its one step in the `guards` job of `.github/workflows/ci.yml`;
>     - the new workspace-root `clippy.toml` (the W1 `disallowed-methods` list only), and the `#[allow(clippy::disallowed_methods)]` lines at storage's delegates and at the crate roots of `crates/sentinel-storage/{tests,benches}/**`.
>   - *A3.2, branch `feat/spec-0003-a3-2-analytical-reader`, closed boundary:*
>     - new `src/analytical/{reader.rs,query.rs}` and `tests/analytical_reader.rs`;
>     - edits in `src/analytical/mod.rs` (moving the shared SQL into `query.rs`) and `benches/storage_bench.rs` (one bench);
>     - the `src/lib.rs` re-export hunk.
>   - *No new dependency* (`parquet`, `sha2` and `duckdb` are already in `Cargo.toml`), so `Cargo.toml` and `Cargo.lock` stay byte-identical.
>   - *SPEC-0027 overlap, settled by SPEC-0027 Amendment A2.*
>     - The new files of A3.1 and A3.2 belong to this amendment, and SPEC-0027's boundary excludes them.
>     - `src/analytical/{mod.rs,partitions.rs}`, `src/lib.rs`, `tests/analytical.rs` and `benches/storage_bench.rs` are shared serialization points. Whichever branch merges second rebases, re-applies only its own hunks and never hand-merges the other's.
>     - **A3.1 may merge before or after SPEC-0027.** Merging it first is recommended, because it is small and on the critical path of SPEC-0026 M1.
>     - The SPEC-0026 M1 host itself merges only after SPEC-0027 (SPEC-0026 A2 §0.3).
>   - *Order between A3.1 and A3.2:* A3.2 branches after A3.1 merges (it moves A3.1's SQL into `query.rs`).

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
  - `write_raw_ohlcv_parquet(figi: &Figi, asset_class: AssetClass, region: &str, provenance: &OhlcvProvenance, bars: &[RawOhlcvBar]) -> Result<PathBuf, StorageError>` (atomic write-to-temp + rename; never overwrites prior immutable snapshots silently). `OhlcvProvenance { source_provider, clock, captured_at }` (A3, SA-7) replaces the A2 `(clock, captured_at)` pair. It stores the per-row `known_at_ns`, `source_provider` and `captured_at_ns`, rejects forming bars (A2; SPEC-0006 A3) and rejects duplicate labels within one call (A3).
  - Every `write_*` method below is a thin delegate to `ParquetWriter` (A3, SA-9), which the SPEC-0026 host uses directly without opening DuckDB. In production only the host writes (A3 single-writer rule W1).
  - `write_corporate_actions_parquet(events: &[CorporateActionEvent]) -> Result<PathBuf, StorageError>`.
  - `write_macro_vintages_parquet(obs: &[MacroObservation]) -> Result<PathBuf, StorageError>` (append-only bitemporal vintages; never updates historical rows in place).
  - `write_immutable_snapshot(dataset_id: &str, payload: &[u8]) -> Result<[u8; 32], StorageError>` (content-addressed SHA-256 archival for retroactively republished datasets like Tesouro Nacional RTN).
  - `write_extracted_kpis_parquet(kpis: &[ExtractedKpi]) -> Result<PathBuf, StorageError>` (preserving `source_file_hash`, `literal_quote`, `page_number`, `review_status`).
- **Arrow IPC Binary Analytical Queries (Rules S3, D4):**
  - `pub async fn query_raw_ohlcv_arrow(&self, figi: &Figi, start_ns: i64, end_ns: i64, as_of_ns: i64) -> Result<AnalyticalBatch, StorageError>`: label range `start_ns..=end_ns`, visibility `known_at_ns <= as_of_ns` (Rule D3, A2), then one row per label across files, keeping the earliest capture (A3, SA-7)
  - `AnalyticalReader` (A3, SA-1): the same queries over an in-memory DuckDB that never opens `analytical.duckdb`, each returning a `ReadProvenance` alongside the batch.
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
python3 tools/check_w1_writer.py --self-test   # Amendment A3.1
python3 tools/check_w1_writer.py               # Amendment A3.1: prints W1_GATE_OK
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
- [ ] `git diff --name-only` contains zero files outside Section 2 (`Scope & Ownership Boundary`), including its Amendment A3 extensions for the milestone being implemented.
- [ ] Zero unrelated auto-formatter churn outside lines changed for this Spec.
