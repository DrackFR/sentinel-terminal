# `crates/sentinel-host` — Subsystem Rules

Inherits `/AGENTS.md`. Authorized by ADR-0001. This crate is Sentinel's out-of-process composition host (SPEC-0026): it runs data connectors, resolves vendor symbols to canonical IDs, persists their output, holds the unlocked BYOK vault and serves the desktop and SQuant over authenticated local IPC.

## 1. Layer Isolation (Rule S1)

- May depend on `sentinel-core`, `sentinel-storage`, `sentinel-providers` and, from SPEC-0026 M2 on, `sentinel-llm`. Nothing else in the workspace.
- MUST NOT depend, directly or transitively, on `sentinel-desktop`, `sentinel-squant`, `sentinel-mcp`, `sentinel-extract`, any UI crate (`tauri`, `tauri-build`, `tauri-specta`, `wry`, `tao`) or any HTTP server crate (`axum`, `actix-web`, `warp`, `tiny_http`, `poem`, `salvo`).
- MUST NOT declare an HTTP client, WebSocket client, DB driver or `chrono` in its own `Cargo.toml`. Network I/O happens only inside `sentinel-providers` (and `sentinel-llm`); database I/O happens only inside `sentinel-storage`.
- No crate depends on `sentinel-host`. The desktop and SQuant reach it only through the `sentinel_core::shp1` wire contract.

## 2. Process & Transport

- Runs as its own OS process: a supervised child of the desktop (`--mode supervised`), or a Unix daemon where a Spec enables it.
- Listens only on an OS-local endpoint: a Windows Named Pipe (`first_pipe_instance(true)`, `reject_remote_clients(true)`) or a Unix Domain Socket (`0600` inside a `0700` directory owned by the current user). Never `TcpListener`/`TcpStream`, never an HTTP server.
- Every connection completes the mutual HMAC-SHA256 handshake of SPEC-0026 §4.3.2 before any operation. Every operation is checked against the role matrix of SPEC-0026 §4.3.4.
- Opens storage only under the profile and data root the supervisor passes (`--profile`, `--data-root`) and calls `StorageConfig::verify_isolation` before touching the disk (SPEC-0027).

## 3. Persistence (single writer)

- Writes analytical data only through `sentinel_storage::ParquetWriter` (SPEC-0003 A3, SA-9). NEVER opens `analytical.duckdb` and never links DuckDB directly.
- Is the only production writer of the `raw_ohlcv`, `corporate_actions`, `macro_pit_vintages`, `extracted_kpis` and snapshot datasets. Never deletes or rewrites a `.parquet` file.
- Every persisted row satisfies Rule D3: `known_at` is never earlier than the moment the value became public. A forming bar is never persisted.
- Every persisted instrument is keyed by a canonical ID (Rule D1). A vendor symbol that does not resolve deterministically is never fetched, persisted or published under a guessed ID.

## 4. Secrets (Rule S5)

- Sole holder of the unlocked vault. Decrypted keys live only in zeroize-on-drop buffers, are read per call and are never cached in plaintext.
- No decrypted key, passphrase, session token or derived sub-key ever appears in a log, an error, a CLI argument, an environment variable or an outbound IPC frame. The only inbound exception is the binary, zeroized `vault.unlock` / `vault.put_secret` frame.
- Logs go to stderr through `tracing` with the redaction layer of SPEC-0026 §4.5.1 (URL query keys such as `token`, `apikey`, `api_token` are scrubbed).

## 5. Production Hygiene (Rules S2, S5, S6)

- Forbidden in non-test code: `unsafe`, `.unwrap()`, `.expect()`, `println!`, `eprintln!`, `dbg!`, and holding a mutex or a DB handle across `.await`.
- All SQLite and Parquet work runs through `sentinel-storage`. Any other filesystem call made after the runtime starts (socket directory, token file, config, boot epoch) runs in `tokio::task::spawn_blocking` or through `tokio::fs`, never directly on a runtime worker.
- Every dependency passes the unchanged `deny.toml`. Time is `jiff` 1.x only.
