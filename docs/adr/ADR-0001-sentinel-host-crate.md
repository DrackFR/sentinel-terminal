# ADR-0001: `crates/sentinel-host` — the out-of-process composition host

- **ADR ID:** `ADR-0001`
- **Status:** `ACCEPTED` (owner, 2026-12-09). The quoted governance text of §3 is applied by the Tech Lead in a separate governance PR after PR #68 merges.
- **Date:** 2026-12-08
- **Author:** Architect
- **Decider:** the human owner
- **Implementing Specs:** `specs/SPEC-0026-composition-host-runtime.md` (the host; first milestone M1 in its Amendment A2, formerly Proposed Amendment PA-2), `specs/SPEC-0006-datahub-and-arrow-ipc.md` Amendment A4 (the desktop side of the bridge), `specs/SPEC-0003-storage-duckdb-byok.md` Amendment A3 (the storage seams the host writes through)
- **Closes when accepted and applied:** SPEC-0026 Pre-Flight Gate item 1 and §4.8 item 1; SPEC-0026 Open Question Q1. It is the "human ADR" that gap G1 asks for (SPEC-0006 A1, SPEC-0011 §3, SPEC-0012).

---

## 1. Context

1. **No production code writes market data today.** `AnalyticalStore::write_raw_ohlcv_parquet` (`crates/sentinel-storage/src/analytical/mod.rs:112`) is called only from tests and benches (`crates/sentinel-storage/tests/analytical.rs`, `crates/sentinel-storage/benches/storage_bench.rs`, `apps/desktop/src-tauri/tests/common/app.rs`). The desktop holds no vendor producer, so every chart is empty unless a test seeded it.
2. **Rule S1 forbids the desktop from fixing that itself.** `apps/desktop` may never link `sentinel-providers` or an HTTP client (`/AGENTS.md` §3 S1; `tools/check_deps.py` row `sentinel-desktop`). Rule S1 also forbids `sentinel-providers` and `sentinel-llm` from linking `sentinel-storage` or a DB driver. No existing crate can both fetch vendor data and persist it.
3. **Rule S5 forbids sending vault keys to the desktop or to SQuant workers.** Decrypted BYOK keys must never enter the WebView or a Python worker (SPEC-0026 §4.1). A process that injects keys into connectors must therefore be separate from both.
4. **The closed workspace map (`/AGENTS.md` §2) has no place for such a process.** Any new top-level crate needs an approved Spec and a human ADR (`/AGENTS.md` §2, §1).
5. **SPEC-0026 already specifies the process,** its wire protocol (`SHP1` over Named Pipes / Unix Domain Sockets, never TCP), its S1 row and its tests. It stops at Pre-Flight item 1 for lack of this ADR.

## 2. Decision (proposed)

Add **one** workspace member, `crates/sentinel-host` (package `sentinel-host`, library `sentinel_host`, binary `sentinel-host`). It is Sentinel's single **out-of-process composition root**:

- It is the only production process that links `sentinel-providers` and `sentinel-storage` together. It runs connectors, resolves vendor symbols to canonical IDs (D1), persists their output through the storage single-writer seam (`sentinel_storage::ParquetWriter`, SPEC-0003 A3 SA-9), and reports completion to the desktop.
- It is the **sole holder of the unlocked BYOK vault** in production. It injects keys into connectors per call and never sends a decrypted key over IPC (S5).
- It runs as a **separate OS process**: a supervised child of the desktop (all platforms), or a Unix daemon (later milestone). The desktop and SQuant talk to it only over the authenticated local `SHP1` protocol, whose codec is the std-only `sentinel_core::shp1` module. No crate ever links `sentinel-host`.
- It opens **no network listener** (no TCP, no HTTP server) and **never opens DuckDB**. Outbound HTTPS stays inside `sentinel-providers` and, from SPEC-0026 M2 on, `sentinel-llm`.

### 2.1 Layer position under Rule S1

`sentinel-host` is a **leaf root**: it sits above every library crate, and nothing depends on it.

```text
             apps/desktop (sentinel-desktop)        sentinel-host  (leaf root, new)
                 |        \                          /     |     \        \
                 |         \  SHP1 over local IPC   /      |      \        \ (M2)
                 |          `------- no link ------'       |       \        \
            sentinel-squant   sentinel-storage   sentinel-providers  sentinel-llm
                 \                 |                   /                /
                  `----------- sentinel-core ---------'----------------'
```

| | Crates |
| --- | --- |
| **May depend on (internal)** | `sentinel-core`, `sentinel-storage`, `sentinel-providers`, `sentinel-llm` (the last one only from SPEC-0026 M2; M1 does not declare it) |
| **Must never depend on, directly or transitively** | `sentinel-desktop`, `sentinel-squant`, `sentinel-mcp`, `sentinel-extract`; UI crates (`tauri`, `tauri-build`, `tauri-specta`, `wry`, `tao`); HTTP **servers** (`axum`, `actix-web`, `warp`, `tiny_http`, `poem`, `salvo`) |
| **Must never declare directly** (they may arrive only transitively, through `sentinel-providers` or `sentinel-storage`) | HTTP clients (`reqwest`, `hyper`, `ureq`), WebSocket clients (`tokio-tungstenite`, `tungstenite`), DB drivers (`duckdb`, `rusqlite`), `chrono` |
| **Must never be depended on by** | any workspace crate. `sentinel-host` stays out of `[workspace.dependencies]` in the root `Cargo.toml`. |

`sentinel-extract` stays forbidden. SPEC-0026 mentions it as an optional Wave 6+ edge. Allowing it later needs a new ADR or an amendment to this one, together with the matching `check_deps.py` row change.

### 2.2 `tools/check_deps.py` row (exact text, applied by SPEC-0026, not by this ADR)

SPEC-0026 §2 and §4.1 own the edit, which lands atomically with the root `Cargo.toml` member line:

```python
WORKSPACE_CRATES = frozenset({ ..., "sentinel-host" })   # check_deps rows 9 -> 10 (Cargo workspace members 8 -> 9)

RULES["sentinel-host"] = Rule(
    frozenset({"sentinel-core", "sentinel-storage", "sentinel-providers", "sentinel-llm"}),
    UI_CRATES | HTTP_SERVERS,
)
```

- **Why not more external bans in the row?** `check_deps.py` checks `forbidden_external` transitively. `sentinel-providers` legitimately pulls `reqwest`/`hyper`, and `sentinel-storage` pulls `duckdb`/`rusqlite`, so listing those here would fail every correct build. Their **direct** declaration is blocked by SPEC-0026's `HOST_CARGO_TOML_CLEAN_OK` gate, and the transitive tree is checked by `HOST_TREE_CLEAN_OK` (no `tauri`, `axum`, `aws-lc-rs` or `webpki-roots`; `chrono` only through `arrow-*`/`parquet`).
- **Closed-world internal edges are unchanged:** `forbidden_internal(crate) = WORKSPACE_CRATES − allowed − {crate}`. Adding `"sentinel-host"` to `WORKSPACE_CRATES` therefore makes every existing row reject an edge to it with no other edit.
- **Self-tests:** the four cases of SPEC-0026 §4.1, appended after the existing ones. They prove that `sentinel-desktop -> sentinel-host`, `sentinel-squant -> sentinel-host`, `sentinel-host -> tauri` and `sentinel-host -> axum` are each rejected.
  - `main` @ `441e81f` already has 33 cases, so these are cases 34–37 (SPEC-0026 §4.1 and §7, corrected as errata, state the rule as `N+4`).
  - The expected outputs become `CHECK_DEPS_SELF_TEST_OK 37 cases` and `CHECK_DEPS_OK 10 workspace members satisfy Rule S1 (direct + transitive)`.

## 3. Proposed governance text (applied by the human after approval; this ADR edits neither file)

### 3.1 `/AGENTS.md` §2 — one new bullet, inserted after the `crates/sentinel-bquant/` bullet

```markdown
- `crates/sentinel-host/` — Out-of-process composition host (ADR-0001, SPEC-0026): the only process that links providers and storage together; sole holder of the unlocked BYOK vault; ingests on demand, persists through the storage single-writer seam and reports to the desktop over authenticated local IPC (`SHP1`, Named Pipes / Unix sockets, never TCP). No crate depends on it.
```

**Separate finding, not part of this decision.** `/AGENTS.md` §2 is already behind the workspace. It still lists `crates/sentinel-bquant/` and omits `crates/sentinel-squant/`, `sentinel-llm`, `sentinel-extract` and `sentinel-mcp`, which SPEC-0011 added (SPEC-0011 §3 lists that `/AGENTS.md` edit as a governance follow-up). Applying only the line above would leave the map inconsistent. The owner should apply the SPEC-0011 map update in the same governance edit.

### 3.2 New file `crates/sentinel-host/AGENTS.md` (full proposed content)

```markdown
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
```

## 4. Consequences

### 4.1 Residual risks (accepted with this decision)

- **Windows pipe DACL.** The host's Named Pipe keeps Windows' default security descriptor. `tokio::net::windows::named_pipe::ServerOptions` offers `first_pipe_instance(true)` and `reject_remote_clients(true)` safely, but setting a custom owner-only DACL needs `create_with_security_attributes_raw`, which is `unsafe`, and the workspace denies `unsafe_code`. No crate already in `Cargo.lock` offers a safe owner-only pipe DACL, and adding one is a new-dependency decision (SPEC-0026 Q3).
  - Consequence: any local user can **connect** to the pipe.
  - No local user can do anything without the 256-bit session key: the mutual HMAC handshake fails, so no op runs and no data or secret leaks.
  - The remaining risk is a **pre-auth denial of service**: holding pipe instances or reconnecting in a loop. It is bounded, not prevented: the 5 s handshake deadline, at most `max_concurrent_connections − 1` unauthenticated connections with the oldest closed first, and a supervisor that treats connect or handshake failures as "unreachable, retry", never as crashes (SPEC-0006 A4.1.3). Under a sustained flood the supervisor's own handshake can also be evicted. A hostile local user can delay host access while the flood lasts, but cannot stop the host, drive the crash breaker to `faulted` or read anything, and access recovers when the flood stops.
  - Revisit if an audited safe DACL wrapper is approved in `deny.toml`.
- **Same-user processes.** Any process of the same OS user can read the session key from the desktop's memory. This is the same trust boundary as SPEC-0027 §4.12 R5.

### 4.2 Effects

- **Positive.**
  - The first production writer of real market data becomes possible without weakening S1 or S5.
  - Vault keys get one owner.
  - The desktop stays free of HTTP and provider code, and `check_deps.py` keeps proving it.
- **Negative.**
  - A second process to supervise, bundle (Tauri sidecar) and keep alive. SPEC-0026 §4.6 specifies restart backoff and a circuit breaker.
  - One more IPC hop for control traffic. Bulk data never crosses it: the host writes Parquet and the desktop reads it through Arrow (S3, D4).
  - Two processes now open the same `state.sqlite3`. SPEC-0027 Amendment A2 makes the state lock shared for normal opens and exclusive only for migration and restore.
- **Neutral.** The Cargo workspace grows from 8 to 9 members, and `tools/check_deps.py` from 9 to 10 rows (it also checks the nested `sentinel-cmd-macro`). The S1 gate gains one row and four self-tests.

## 5. Alternatives considered

| Option | Verdict |
| --- | --- |
| Run providers inside the desktop process | **Rejected.** Violates S1 (`desktop -> providers`, `desktop -> reqwest`) and puts vault keys in the UI process (S5). |
| Put the host under `apps/host/` | **Rejected.** `apps/` holds UI shells. The host is a headless Rust binary like `crates/sentinel-mcp` (SPEC-0014). SPEC-0026 Q1 recommends `crates/`. |
| Fold the host into `sentinel-mcp` | **Rejected.** `sentinel-mcp` is a read-only stdio server that must never link providers or HTTP (its S1 row). Merging would break that guarantee. |
| Let `sentinel-providers` write Parquet directly | **Rejected** for analytical datasets. Providers may not link storage (S1). The SPEC-0007 recorder's own `stream_*` Parquet is the single, already-approved exception and stays in providers. |
| A Python or Node sidecar | **Rejected.** Outside the frozen stack (`/AGENTS.md` §1), and it would duplicate the Rust connectors. |

## 6. Approval checklist (for the owner)

- [x] Approve the decision in §2 and the S1 position in §2.1 (owner, 2026-12-09).
- [x] Apply the `/AGENTS.md` §2 line of §3.1, and decide whether to apply the pending SPEC-0011 map update with it (Tech Lead, PR #91, 2026-12-09).
- [x] Create `crates/sentinel-host/AGENTS.md` with the content of §3.2. This can be done by hand, or by the Architect in a governance PR. It is the only file under `crates/sentinel-host/` created before SPEC-0026 starts (Tech Lead, PR #91, 2026-12-09).
- [ ] Record the decision in `docs/ledger.json` (`decisions`) and set this ADR's status to `ACCEPTED`.
