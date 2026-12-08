# `crates/sentinel-storage` — Subsystem Rules

Inherits `/AGENTS.md`. This crate owns local analytical persistence, transactional state, the encrypted BYOK credential vault, and deterministic point-in-time query guards.

## 1. Layer Isolation (Rule S1)

- Depends ONLY on `sentinel-core` for canonical data types; MUST NOT depend on `sentinel-providers`, `sentinel-bquant`, `apps/desktop`, or HTTP clients.
- Contains **zero domain/business rules** (no corporate action modeling policies, no UI formatting, no vendor parsing).
- All DuckDB, Parquet, and SQLite operations MUST execute off the UI/async reactor thread via `tokio::task::spawn_blocking` (Rule S2).

## 2. Analytical Persistence: DuckDB + Immutable Parquet

- **DuckDB** runs in-process (zero external server) over immutable **Apache Parquet** files partitioned by `asset_class`, `region`, and `year`.
- Apache DataFusion may complement SQL/DataFrame execution natively over Arrow without C++ FFI overhead.
- **Exclusive write ownership:** The Rust core holds sole write access to production DuckDB/Parquet files; external/BQuant consumers MUST open production storage strictly read-only.
- **Optional tick/orderbook recorder:** Continuous real-time streams (perps L2/trades, Polymarket/Kalshi books) route to Zstd/Parquet snapshots+deltas or an optional **QuestDB** connector (QWP/Arrow), never high-concurrency row-by-row writes into DuckDB.
- Retroactively republished datasets (e.g., Tesouro Nacional RTN spreadsheets) MUST be stored as immutable snapshots keyed by content SHA-256 hash.

### Building DuckDB (dev, CI, release)

- **Dev and CI link the prebuilt DuckDB.** They never compile DuckDB's C++. `libduckdb-sys` (`download-lib`) fetches the shared library pinned in its `.duckdb-release` (DuckDB v2.0.1) once, over HTTPS. It caches it in `<target-dir>/duckdb-download/<triple>/<version>` and copies `duckdb.dll` / `libduckdb.so` into its build-script `OUT_DIR`. Cargo puts that directory on `PATH` / `LD_LIBRARY_PATH`, so a plain `cargo test -p sentinel-storage` or `cargo run` finds the library with no setup. Parquet is built into the official library. The `parquet` feature is only needed with `bundled`.
- **The crate verifies no checksum of the download.** CI pins the SHA-256 of the linked `libduckdb.so` (`LIBDUCKDB_SO_SHA256` in `.github/workflows/ci.yml`). Update that pin together with any `libduckdb-sys` bump.
- **Offline or local copy:** set `DUCKDB_LIB_DIR` to a directory that holds the library and its import library from a `duckdb-shared-libs-<platform>.tar.gz` release archive. On Windows that is `duckdb.dll` + `duckdb.lib`; on Linux it is `libduckdb.so`. The build then skips the download. A binary run outside Cargo needs the library next to it or on `PATH` / `LD_LIBRARY_PATH`.
- **Release/distribution builds** that must ship one self-contained binary enable the opt-in feature `duckdb-bundled`. It compiles DuckDB with Parquet from source and links it statically, for example `cargo build -p sentinel-desktop --release --features sentinel-storage/duckdb-bundled`. It is slow and RAM/disk heavy, so never enable it for dev or CI.

## 3. Transactional State & Encrypted BYOK Vault (SQLite)

- **SQLite** stores local transactional state: watchlists, workspace layouts, job metadata, and provider entitlements.
- User API keys (Brapi, EODHD, Tiingo, Finnhub, Twelve Data, Massive, Databento, Interactive Brokers, LLM keys) live exclusively in the local **AES-256-GCM** encrypted vault.
- Keys MUST NEVER be written to Git, plaintext config files, panic messages, or structured logs (Rule S5).

## 4. Memory Budget & Analytical Transport (Rule S3, D4)

- Enforce configurable DuckDB `memory_limit` (default operational target: **256 MB** cache within the 1,500 MB total app budget).
- Query results exceeding **1,000 rows** MUST be exported as **Apache Arrow `RecordBatch` / Arrow IPC** streams—never serialized to JSON.
- CI tracks p95 analytical query latency and memory ceiling on reproducible Parquet fixtures (multi-factor screen, bitemporal macro join, corporate actions recalculation).

## 5. Deterministic Look-Ahead Bias Protection

- Every point-in-time query helper MUST enforce `known_at <= as_of_date` at the SQL/storage predicate level.
- Maintain a mandatory deterministic look-ahead bias regression test (modeled on ALFRED CPI/PAYEMS audits): querying January CPI with `as_of_date = Jan 15` (prior to mid-February release) MUST fail the build if any future observation or post-`known_at` revision leaks.

## 6. Production Hygiene (Rules S2, S5)

- Forbidden in non-test code: `.unwrap()`, `.expect()`, `println!`, `dbg!`, and holding mutex/DB locks across `.await`.
