# SPEC-0026: Composition Host Runtime — Out-of-Process Provider/DataHub Bridge, BYOK Vault Injection & Authenticated Local LLM Gateway IPC

- **Spec ID:** `SPEC-0026`
- **Status:** `Draft`
- **Execution Wave:** `Wave 5b (Pre-Flight for Live Feeds, NASK/MATRIX & Live SPEC-0018 — after SPEC-0011, SPEC-0006, and SPEC-0012 merge; disjoint from Wave 6 SQuant/Extract worktrees)`
- **Model Routing (Implementer):** `Claude Opus 5.5 (high effort)` *(alternate: `Antigravity Gemini 4 Neon`)*
- **Model Routing (Reviewer):** `Antigravity Gemini 4 Neon (clean context)` *(alternate: `Claude Opus 5.5 (high effort)`, clean context, never the implementing session)*
- **Depends On:**
  - **Hard:** `SPEC-0001`, `SPEC-0002`, `SPEC-0003` *(+ Storage Amendments SA-1, SA-9, SA-10 in §4.8)*, `SPEC-0004` *(`ProviderRegistry`, `HttpGateway`, `SecretString`, Wave 2 official/Brapi connectors)*, `SPEC-0006` *(Amendment A1: `DataHubBroker`, `BrokerPublisher`, `DataHubTopic`, `FreshnessPolicy`)*, `SPEC-0011` *(crate scaffold `crates/sentinel-host`, `sentinel-squant` rename, core `MarketTickPayload` / `DataHubSink` / `ProviderId` reconciliation, `tools/check_deps.py` S1 row, root `Cargo.toml` member)*, `SPEC-0012` *(`LlmGateway`, `CredentialSource`, `UsageSink`, `RoutingConfig`, `EgressPolicy`)*
  - **Optional / Soft (activated cleanly when present):** `SPEC-0007` *(real-time streaming connectors & local Zstd/Parquet recorder)*, `SPEC-0010` *(global EOD & filings connectors: EODHD, Tiingo, SEC EDGAR, CVM)*, `SPEC-0025` *(Entity Resolution / "Rosetta Stone" OpenFIGI + GLEIF + OpenData.org resolver implementing `sentinel_core::EntityResolver` — degrades fail-closed to canonical-FIGI-only pass-through until `SPEC-0025` lands)*
- **Target Subsystem(s):** `crates/sentinel-host` *(new binary + library crate `sentinel-host` / `sentinel_host`; requires Approved Spec / Human ADR sign-off under `/AGENTS.md` §2 Closed Workspace Map)*
- **Branch / Worktree Convention:** `feat/spec-0026-composition-host-runtime`
- **Architectural References:** `/AGENTS.md`, `docs/architecture/01-data-architecture-and-sources.md`, `docs/architecture/02-engineering-governance-and-ui.md`, `specs/SPEC-0006-datahub-and-arrow-ipc.md` *(Amendment A1)*, `specs/SPEC-0012-llm-gateway-multi-provider-byok.md` *(Gap G1)*, `specs/SPEC-0014-native-mcp-server.md`, `specs/SPEC-0018-squant-ai-assistant.md`
- **Closes Open Risk:** `R2` (`MEDIUM` in `docs/ledger.json`: *"Composition host that injects providers into the DataHub and keys into the LLM gateway is not specced"*) and **Gap G1** referenced by `SPEC-0006`, `SPEC-0007`, `SPEC-0012`, `SPEC-0013`, and `SPEC-0018`.

---

## 1. Goal

Deliver **`crates/sentinel-host`** (`sentinel-host`), Sentinel's single out-of-process **Composition Host Runtime** that cleanly bridges local persistence (`sentinel-storage`), external data ingestion (`sentinel-providers`), entity resolution (`SPEC-0025`), and the multi-provider LLM gateway (`sentinel-llm`) **without violating Rule S1 or Rule S5**:

- `apps/desktop/src-tauri` (`sentinel-desktop`) stays **100% free** of `sentinel-providers`, `sentinel-llm`, and every HTTP/WebSocket client crate (`reqwest`, `hyper`, `ureq`, `tokio-tungstenite`);
- `crates/sentinel-providers` and `crates/sentinel-llm` stay **100% free** of `sentinel-storage` and database drivers;
- `sentinel-host` is the **sole holder of the unlocked AES-256-GCM BYOK `Vault`**, injecting zeroize-on-drop credentials per call into `sentinel-providers` connectors and `sentinel-llm`'s `LlmGateway` while guaranteeing decrypted keys **never** cross IPC, never enter `apps/desktop` WebView or `sentinel-squant` Python worker environments, and never appear in logs;
- live vendor envelopes flow into `apps/desktop`'s `DataHubBroker` strictly through `SPEC-0006`'s frozen **`BrokerPublisher` / `DataHubPublisher` seam** over an authenticated, OS-native local IPC protocol (**`SHP1`** over Windows Named Pipes / Unix Domain Sockets — never TCP/HTTP), with zero parallel broker or second injection path;
- `apps/desktop` (AI cockpit) and `sentinel-squant` (`SPEC-0018` `GatewayIpcClient` and `sq.ai` broker) consume `LlmGateway` through the same local authenticated IPC endpoint under host-enforced egress policies, per-client rate/micro-USD budgets, and an append-only audit trail.

When complete, `sentinel-host` boots in both **supervised** (desktop child) and **standalone daemon** modes, passes full offline integration suites (mutual-auth handshake, demand-driven provider ingestion into an in-process `DataHubBroker` via `BrokerPublisher`, Parquet persistence, vaulted LLM streaming/structured calls, `sq.ai` RBAC isolation, crash/EOF cleanup, secret-redaction scans) with zero live network calls, and satisfies `python3 tools/check_deps.py` and `cargo deny check`.

---

## 2. Scope & Ownership Boundary

The implementing agent is authorized to create or modify **ONLY** the paths listed below inside an isolated Git Worktree. The `SPEC-0011` skeleton (`crates/sentinel-host/Cargo.toml`, `crates/sentinel-host/src/lib.rs`) is taken over and extended by this Spec. Touching any unlisted file is a blocking violation.

### Authorized Paths (Closed List)
- `crates/sentinel-host/Cargo.toml`
- `crates/sentinel-host/src/**` *(library `sentinel_host` + binary `src/main.rs`)*
- `crates/sentinel-host/config/**` *(`default_host.toml`)*
- `crates/sentinel-host/tests/**` *(offline integration, mutual-auth, DataHub bridge, LLM IPC, RBAC, redaction, golden `SHP1` wire fixtures)*
- `crates/sentinel-host/benches/**` *(`host_ipc_bench.rs`)*

### Protected / Read-Only Paths
- `/AGENTS.md`, `/CLAUDE.md`, `crates/*/AGENTS.md`, `apps/*/AGENTS.md` *(authoring `crates/sentinel-host/AGENTS.md` and updating `/AGENTS.md` §2 are Architect governance edits, §4.8)*
- `Cargo.toml` (root), `Cargo.lock`, `deny.toml`, `rust-toolchain.toml`
- `crates/sentinel-core/**`, `crates/sentinel-storage/**`, `crates/sentinel-providers/**`, `crates/sentinel-squant/**`, `crates/sentinel-llm/**`, `crates/sentinel-mcp/**`, `crates/sentinel-extract/**`
- `apps/desktop/**` *(the thin desktop supervisor + `HostDataHubBridge` adapter is a narrow `SPEC-0006` Amendment A2 / follow-up edit listed in §4.8, NOT owned here)*
- `python/**`, `tools/**` *(including `tools/check_deps.py`, §4.8)*
- `docs/architecture/**`, `docs/ledger.json`, `docs/progress.json`, `docs/history.jsonl`, `docs/progress.html`
- `specs/**`, `.sentinel/**`

> **Worktree, Branch & PR Hygiene:**
> - Create the worktree on `feat/spec-0026-composition-host-runtime` from an up-to-date `main` that satisfies the Pre-Flight Gate below.
> - Push the branch and open a **draft PR** immediately before the first substantive commit lands; commit and push often so CI runs on the PR.
> - Do **NOT** commit `docs/progress.*`. Do **NOT** commit `Cargo.lock` if executing in parallel with another Rust Spec (reconcile `Cargo.lock` centrally on `main` at wave merge; if running sequentially as Wave 5b with `--locked` CI, coordinate lockfile ownership with the Architect).
> - Never run repo-wide formatters.
>
> **Pre-Flight Gate (hard stop if unsatisfied):**
> Before writing code, the implementer MUST verify on `main` that:
> 1. Human ADR / Approved Spec sign-off updated `/AGENTS.md` §2 to authorize `crates/sentinel-host/`.
> 2. Root `Cargo.toml` lists `"crates/sentinel-host"` in `[workspace].members`.
> 3. `tools/check_deps.py` includes the `sentinel-host` S1 rule (§4.8 item 3) and passes `--self-test`.
> 4. `SPEC-0006` (`DataHubBroker`, `BrokerPublisher`), `SPEC-0011` (extended `MarketTickPayload` + `ProviderId` / `SPEC-0012` vault-key reconciliation), and `SPEC-0012` (`LlmGateway`) are merged.
> 5. Storage Amendments `SA-1` and `SA-9` (`ParquetWriter` or lock-free write path) are merged (`SA-10` is soft with JSONL fallback).
>
> If any hard pre-flight item is missing, stop and report `BLOCKED: pre-flight` instead of editing protected paths.

---

## 3. Out of Scope

- **Any UI, Tauri command, or WebView code** (`apps/desktop/**`, `KEYS` passphrase modal, `NASK` right-rail, `MATRIX` grid, host status banner). The thin `apps/desktop/src-tauri/src/host/` supervisor + `HostDataHubBridge` wiring is tracked as Cross-Spec Need §4.8 item 6 so `SPEC-0026` keeps a single-crate boundary.
- **Re-implementing `DataHubBroker`, tick coalescing, or freshness watchdogs.** `SPEC-0006` owns the single `DataHubBroker` and its bounded ring buffers. `sentinel-host` NEVER duplicates the broker or invents a second injection path; it drives producers through `sentinel_core::DataHubPublisher` and forwards envelopes into `BrokerPublisher::publish`.
- **Re-implementing provider connectors, HTTP gateways, rate limiters, or LLM adapters.** Those live exclusively in `crates/sentinel-providers` (`SPEC-0004`/`0007`/`0010`) and `crates/sentinel-llm` (`SPEC-0012`).
- **Exposing any TCP, HTTP, or WebSocket listener** (`127.0.0.1:<port>` or `0.0.0.0:<port>`). Local IPC uses OS-native Named Pipes (Windows) and Unix Domain Sockets (Linux/macOS) exclusively — eliminating DNS-rebinding/`Origin` surfaces and keeping HTTP server crates (`axum`, `hyper`, `warp`, `actix-web`) completely out of the dependency graph.
- **Implementing the Rosetta Stone entity-resolution HTTP connectors** (OpenFIGI, GLEIF, OpenData.org). Those belong to `SPEC-0025` (Open Risk R1). This Spec defines the exact `Arc<dyn EntityResolver + Send + Sync>` injection slot and ships a fail-closed `CanonicalPassthroughResolver` until `SPEC-0025` lands.
- **Hosting `sentinel-mcp` or running SQuant Python workers inside `sentinel-host`.** `sentinel-mcp` (`SPEC-0014`) remains a standalone stdio binary reading immutable Parquet; `sentinel-squant` (`SPEC-0009`/`SPEC-0015`) continues to be supervised by `apps/desktop/src-tauri/src/squant/` and calls `sentinel-host` over `SHP1` strictly for `llm.*` ops (`SPEC-0018`).
- **Executing `unsafe` code.** Root `Cargo.toml` sets `unsafe_code = "deny"`; every OS IPC, ACL, and parent-liveness mechanism in this Spec uses 100% safe Rust.
- **Promoting any of the 82 command statuses in `crates/sentinel-core/src/registry.rs`.** This Spec is runtime infrastructure; commands remain at their current status.

---

## 4. Contracts & Types

`sentinel-host` MUST obey **S1** (§4.1), **S2** (zero `.unwrap()`, `.expect()`, or locks across `.await`; every blocking storage/FS call via `spawn_blocking`), **S3/D4** (zero >1,000-row tabular JSON over IPC; bulk historical batches persist to Parquet and are read via Arrow IPC), **S4/D2** (single `DataHubBroker` flow via `BrokerPublisher`), **S5** (zero `println!`/`dbg!`, zero plaintext keys in logs, errors, CLI argv, env vars, or IPC payloads; all key material `Zeroizing`), **S6** (permissive licenses passing unchanged `deny.toml`; `jiff` 1.x only, never `chrono`), **D1** (canonical IDs before storage or publish), **D3** (mandatory `as_of` / raw OHLCV separation), and **D5** (explicit freshness badges & provenance). Public async traits use `fn ... -> impl Future<Output = ...> + Send`, never `async fn`.

### 4.1 Rule S1 & S5 Preservation — Why a Composition Host Exists

Sentinel's operational constitution enforces two mutually constraining isolation boundaries that cannot both be satisfied inside `apps/desktop/src-tauri`:

1. **Rule S1 (Unidirectional Layer Hierarchy):** `sentinel-desktop` and `sentinel-squant` may NEVER link `sentinel-providers`, `sentinel-llm`, `sentinel-extract`, `sentinel-mcp`, or any HTTP/WebSocket client (`reqwest`, `hyper`, `ureq`, `tokio-tungstenite`). Simultaneously, `sentinel-providers` and `sentinel-llm` may NEVER link `sentinel-storage` or database drivers (`duckdb`, `rusqlite`).
2. **Rule S5 (Zero Secret Exposure):** Decrypted BYOK keys from `sentinel_storage::Vault` must NEVER enter WebView JS/TS memory, `sentinel-squant` Python worker environments, `sentinel-mcp` (`SPEC-0014` §4.1), logs, or IPC messages.

Placing a dedicated out-of-process composition root at **`crates/sentinel-host`** resolves both constraints without weakening any S1/S5 gate:

```mermaid
flowchart LR
    subgraph Desktop["apps/desktop (sentinel-desktop) — NO HTTP, NO Vault Keys"]
        UI["WebView UI + Command Bar + Perspective"]
        Broker["DataHubBroker (SPEC-0006) — BrokerPublisher seam"]
        SQuant["sentinel-squant Host + WorkerPool (GatewayIpcClient, SPEC-0018)"]
        Bridge["HostDataHubBridge + Supervisor (SPEC-0006 A2)"]
        UI <-->|"tauri-specta + SNF1 Arrow"| Broker
        UI <-->|"squant_control / arrow"| SQuant
        Bridge -->|"BrokerPublisher::publish()"| Broker
        Broker -.->|"0->1 / 1->0 topic demand"| Bridge
    end

    subgraph Host["crates/sentinel-host (sentinel-host) — Composition Root"]
        IPC["SHP1 Local IPC Server (Named Pipe / Unix Socket 0600 + 256-bit Mutual HMAC Auth)"]
        Vault["VaultHost (Sole Unlocked Vault — AES-256-GCM + Zeroizing)"]
        Ingest["HostIngestPublisher (impl DataHubPublisher / DataHubSink)"]
        Prov["ProviderOrchestrator (sentinel-providers: Wave 2/3/4)"]
        Res["EntityResolver (SPEC-0025 / Passthrough)"]
        LLM["LlmGateway (SPEC-0012 — VaultCredentialSource + HostUsageSink)"]
        Vault -.->|"per-call Zeroizing key"| Prov
        Vault -.->|"per-call Zeroizing key"| LLM
        Res --> Prov
        Prov --> Ingest
        Ingest --> IPC
        LLM <--> IPC
    end

    subgraph Disk["Local Storage (<data_root>)"]
        Parquet["Immutable Parquet Partitions (OHLCV, Macro PIT, Corp Actions, stream_*)"]
        SQLite["state.sqlite3 (WAL — byok_vault, ingestion_jobs, llm_audit)"]
    end

    Bridge <==>|"SHP1 (ClientRole::Desktop)"| IPC
    SQuant <==>|"SHP1 (ClientRole::Squant: llm.* only)"| IPC
    Prov -->|"ParquetWriter (SA-9) + Recorder"| Parquet
    Vault <--> SQLite
    LLM -->|"HostUsageSink"| SQLite
    Broker -->|"AnalyticalReader (SA-1, lock-free)"| Parquet
```

**S1 Dependency Position of `sentinel-host`:**

| Crate | Allowed Internal Deps | Forbidden (Direct + Transitive) | Forbidden (Direct Only) |
|---|---|---|---|
| `sentinel-host` | `sentinel-core`, `sentinel-storage`, `sentinel-providers`, `sentinel-llm` *(optional Wave 6+: `sentinel-extract`)* | `sentinel-desktop`, `sentinel-squant`, `sentinel-mcp`, UI crates (`tauri`, `tauri-build`, `tauri-specta`, `wry`, `tao`), HTTP servers (`axum`, `actix-web`, `warp`, `tiny_http`, `poem`, `salvo`) | HTTP clients (`reqwest`, `hyper`, `ureq`, `tokio-tungstenite`), DB drivers (`duckdb`, `rusqlite`), `chrono` |

- **Leaf-root invariant:** **Zero** other workspace crates may depend on `sentinel-host`. `sentinel-desktop` and `sentinel-squant` communicate with `sentinel-host` strictly over the frozen `SHP1` OS IPC wire contract (§4.3), never by linking `sentinel-host`.
- **Single TLS stack:** Outbound HTTPS/WSS remains solely inside `sentinel-providers` and `sentinel-llm`, both pinned to `reqwest 0.12` + `rustls` (`ring` provider) + native roots (`no aws-lc-rs`, `no webpki-roots`, `no chrono`).

### 4.2 Workspace Placement, Process Model & CLI (`src/main.rs`, `src/config.rs`)

- **Placement:** `crates/sentinel-host/` (mirrors `crates/sentinel-mcp/` as a workspace binary + library crate: `[[bin]] name = "sentinel-host", path = "src/main.rs"`, `[lib] name = "sentinel_host", path = "src/lib.rs"`). Because `/AGENTS.md` §2 defines a Closed Workspace Map, creating this top-level crate directory requires Architect + Human approval of this Spec (recorded in §4.8 item 1).
- **CLI (hand-parsed from `std::env::args_os`, no CLI parser crate):**
  ```text
  sentinel-host serve
    --data-root <DIR>
    [--mode supervised|daemon]             (default: supervised)
    [--ipc-endpoint <NAME_OR_PATH>]        (optional; auto-generated per-session if omitted)
    [--auth-token-stdin | --auth-token-file <PATH>]
    [--config <TOML_PATH>]                 (default: <data_root>/host/host.toml)
    [--duckdb-memory-mb <N>]               (default: 128; range 32..=512)
    [--log-level error|warn|info|debug]    (default: info)
  sentinel-host --version
  ```
  - `--data-root` is mandatory (`SENTINEL_DATA_ROOT` is the sole env fallback; all other env vars are ignored and never logged).
  - Exactly one token source is mandatory in `serve`: `--auth-token-stdin` (required in `supervised` mode) or `--auth-token-file <PATH>` (allowed in `daemon` mode). Passing a secret on the command line or via an environment variable is **forbidden** (visible in `ps`/Task Manager; Rule S5).
  - Diagnostics go strictly to **stderr** via `tracing-subscriber` with a mandatory redaction filter; `stdout` is unused except for `sentinel-host --version` (single `std::io::Write` call, keeping `print_stdout`/`print_stderr` = `deny`).
- **Configuration (`<data_root>/host/host.toml`, defaults embedded in `config/default_host.toml`):**
  ```rust
  #[derive(Debug, Clone, serde::Deserialize)]
  #[serde(deny_unknown_fields)]
  pub struct HostConfig {
      pub heartbeat_interval_ms: u32,        // default: 5_000 (range 1_000..=30_000)
      pub unsubscribe_linger_ms: u32,        // default: 5_000 (prevents WS churn on tab switch)
      pub shutdown_grace_ms: u32,            // default: 5_000 (range 1_000..=15_000)
      pub max_concurrent_connections: u16,   // default: 16 (range 2..=64)
      pub ingest_queue_capacity: usize,      // default: 4_096 envelopes
      pub recorder_enabled: bool,            // default: true when SPEC-0007 is linked
      pub llm_daily_budget_micro_usd: u64,   // default: 25_000_000 ($25.00/day host ceiling)
      pub llm_squant_daily_budget_micro_usd: u64, // default: 5_000_000 ($5.00/day cap for sq.ai)
      pub llm_max_requests_per_minute: u32,  // default: 60 (host-level cap across all clients)
      pub sec_edgar_user_agent: Option<String>, // RFC-compliant "<App> <Email>" when SEC enabled
      pub routing_config_path: Option<std::path::PathBuf>, // optional override for SPEC-0012 RoutingConfig
      pub user_llm_manifests_dir: Option<std::path::PathBuf>, // optional override for local models (Ollama/vLLM)
      pub user_llm_pricing_path: Option<std::path::PathBuf>,
  }
  ```
  Unknown keys fail startup with exit code `2`.

### 4.3 Local Authenticated IPC Protocol (`SHP1`) & Security (`src/ipc/`)

Module layout: `src/ipc/{mod.rs, transport.rs, frame.rs, auth.rs, protocol.rs, server.rs}`.

#### 4.3.1 OS-Native Transport & ACLs (Zero TCP, Zero `unsafe`)
- **Windows:** Named Pipe `\\.\pipe\sentinel-host-<session_id_16hex>` via `tokio::net::windows::named_pipe::ServerOptions`:
  - First listener instance MUST set `first_pipe_instance(true)` (fails closed if a rogue process already squatted the pipe name) and `reject_remote_clients(true)` on every instance.
  - Pipe mode: byte stream, full duplex, max instances = `max_concurrent_connections`.
- **Linux / macOS:** Unix Domain Socket `<runtime_dir>/sentinel-host-<session_id_16hex>.sock` via `tokio::net::UnixListener`:
  - `<runtime_dir>` defaults to `$XDG_RUNTIME_DIR/sentinel` (Linux) or `<data_root>/run` (macOS/fallback), created/verified with mode `0700` owned by `geteuid()`. Refuses to start (exit `2`) if permissions are broader than `0700` or owned by another UID.
  - Socket file permissions immediately restricted to `0600`; any stale socket file is unlinked only after verifying no live process responds on it.
  - Every accepted `UnixStream` checks `stream.peer_cred()?.uid() == current_uid` (100% safe `tokio` API); mismatches are closed immediately and logged.
- **Zero TCP/HTTP:** `crates/sentinel-host/src/**` NEVER uses `TcpListener`, `TcpStream`, or any HTTP server crate (enforced by source-scan test).

#### 4.3.2 Mutual Session Token Handshake (Anti-Hijacking)
- **Token delivery:**
  - `supervised` mode (`--auth-token-stdin`): supervisor generates 32 random bytes (`getrandom`), writes 64 lowercase hex chars + `\n` to child `stdin`, and holds `stdin` open as the liveness pipe. Host reads the line into `Zeroizing<String>`, decodes into `Zeroizing<[u8; 32]>`, and wipes the line buffer immediately.
  - `daemon` mode (`--auth-token-file <PATH>`): host verifies file metadata is owner-only (`0600` on Unix; non-world-readable) before reading 64 hex chars into `Zeroizing<[u8; 32]>`, refusing to start (exit `2`) if overly permissive or malformed.
  - **Per-role derived sub-keys (least privilege):** Using HKDF/HMAC-SHA256 from the root `session_token`, the host derives role-scoped keys:
    - `K_desktop = HMAC-SHA256(session_token, b"sentinel-host-v1:role:desktop")`
    - `K_squant  = HMAC-SHA256(session_token, b"sentinel-host-v1:role:squant")`
    - `K_admin   = HMAC-SHA256(session_token, b"sentinel-host-v1:role:admin")` (enabled in `daemon` mode only)
    The desktop supervisor passes **only** `K_squant` (never `session_token` or `K_desktop`) to `SquantHostConfig` for `SPEC-0018`'s `GatewayIpcClient`, so even a compromised SQuant control layer can never invoke vault, shutdown, or DataHub admin commands!
- **3-message mutual challenge-response (5 s hard handshake timeout):**
  1. **Client → Host (`Hello`):** `{ protocol_version: 1, client_role: "desktop" | "squant" | "admin", client_nonce_hex: <64 hex> }`
  2. **Host → Client (`Challenge`):** `{ host_pid: u32, host_nonce_hex: <64 hex>, host_mac_hex: HMAC-SHA256(K_role, b"sentinel-host-v1:server:" || client_nonce || host_nonce) }`
     - Client verifies `host_mac_hex` in constant time (`subtle::ConstantTimeEq`). Failure aborts immediately, defeating pipe/socket squatting.
  3. **Client → Host (`Auth`):** `{ client_mac_hex: HMAC-SHA256(K_role, b"sentinel-host-v1:client:" || role_str || host_nonce || client_nonce) }`
     - Host verifies `client_mac_hex` in constant time. Failure immediately closes the connection and records a redacted auth-failure warning (never logs keys or MACs).
  4. **Host → Client (`Ready`):** `{ host_version: String, protocol_version: 1, capabilities: Vec<String>, vault_unlocked: bool, active_providers: Vec<String> }`.

#### 4.3.3 Frozen Binary Frame Layout (`SHP1`)
Every message on the local pipe/socket uses a 20-byte fixed little-endian header:

```text
offset  0 : [u8; 4]  magic        = b"SHP1"
offset  4 : u8       version      = 1
offset  5 : u8       frame_kind   (1 = ControlReq, 2 = ControlResp, 3 = DataHubEnvelope,
                                   4 = LlmStreamEvent, 5 = Heartbeat, 6 = Error)
offset  6 : u16 LE   flags        (reserved; MUST be 0 in v1)
offset  8 : u64 LE   request_id   (non-zero for request/response/stream; 0 for unsolicited pushes)
offset 16 : u32 LE   payload_len  (0..=4_194_304; hard 4 MiB ceiling)
offset 20 : [u8; payload_len]     UTF-8 JSON payload (strictly control/tick metadata, NEVER >1,000 analytical rows)
```

- **Bounds & Fail-Closed Parsing:** Invalid `magic`, `version != 1`, unknown `frame_kind`, `flags != 0`, or `payload_len > 4_194_304` (or `> 262_144` for `DataHubEnvelope`) immediately terminates the connection and increments `ipc_protocol_errors`.
- **Zero-copy / S1 client note:** Because `SHP1` is a 20-byte header + small JSON DTOs, `apps/desktop/src-tauri` (`HostDataHubBridge`, §4.8) and `crates/sentinel-squant` (`GatewayIpcClient`, `SPEC-0018` §4.1) decode it with zero dependency on `sentinel-host` and zero HTTP crates, validated against shared golden byte fixtures in `crates/sentinel-host/tests/fixtures/shp1/`.

#### 4.3.4 Role-Based Operation Matrix (`ClientRole` RBAC)

| Operation (`op`) | Allowed Roles | Description & Bounds |
|---|---|---|
| `health.ping` | `Desktop`, `Squant`, `Admin` | Returns host uptime, memory RSS, vault lock state, provider health map |
| `datahub.subscribe` | `Desktop`, `Admin` | Registers demand for canonical `DataHubTopic` string (validated via `DataHubTopic::from_str`; ≤ 256 bytes) |
| `datahub.unsubscribe` | `Desktop`, `Admin` | Decrements demand; starts `unsubscribe_linger_ms` timer before deactivating connector |
| `provider.trigger_sync` | `Desktop`, `Admin` | Requests bounded batch TET sync (e.g. `macro:pit:*`, OHLCV backfill, filings) persisting to Parquet |
| `provider.list_status` | `Desktop`, `Admin` | Lists registered `ProviderManifest` summaries + health state (zero secrets) |
| `identity.resolve` | `Desktop`, `Admin` | Queries injected `EntityResolver` (`SPEC-0025` / passthrough); returns `Option<ResolvedIdentity>` (read-only, D1) |
| `vault.unlock` | `Desktop`, `Admin` | Unlocks `Vault` with passphrase or 32-byte key material (zeroized immediately after KDF) |
| `vault.lock` | `Desktop`, `Admin` | Drops unlocked `Vault` (zeroizing master key) and cancels BYOK-dependent streams |
| `vault.put_secret` | `Desktop`, `Admin` | Stores encrypted BYOK secret in `Vault`; request buffer zeroized on drop |
| `vault.delete_secret` | `Desktop`, `Admin` | Deletes BYOK secret from `Vault` |
| `vault.list_metadata` | `Desktop`, `Admin` | Returns `Vec<SecretMetadata>` (`provider_id`, `key_name`, `updated_at_utc` — NEVER plaintext values) |
| `llm.list_profiles` | `Desktop`, `Squant`, `Admin` | Returns `Vec<LlmProfileInfo>` (id, display name, provider kind, locality, capabilities, pricing `as_of`) |
| `llm.plan` | `Desktop`, `Squant`, `Admin` | Dry-run `LlmGateway::plan` → `RoutePlan` + worst-case `CostEstimate` (for egress-consent UI) |
| `llm.stream` | `Desktop`, `Squant`, `Admin` | Starts streaming completion → `FrameKind::LlmStreamEvent` sequence (`Started`, `TextDelta`, `ToolCallDelta`, `Usage`, `Finished`, `Error`) |
| `llm.complete_structured` | `Desktop`, `Squant`, `Admin` | Runs `LlmGateway::complete_structured` with JSON Schema validation + bounded repair |
| `llm.cancel` | `Desktop`, `Squant`, `Admin` | Aborts in-flight LLM `request_id` (caller may cancel only its own connection's requests) |
| `llm.update_config` | `Desktop`, `Admin` | Hot-swaps `RoutingConfig` (egress mode `Standard`/`LocalOnly`/`Offline`, routing chains) |
| `host.shutdown` | `Desktop`, `Admin` | Initiates graceful 5 s shutdown sequence (§4.6) |

Any call outside the caller's allowed role returns `FrameKind::Error { code: "FORBIDDEN_ROLE", ... }` without invoking the handler.

---

### 4.4 Exact Alignment with `SPEC-0006` Producer Injection Seam (`src/ingest/`)

> **Architectural Invariant (NO Second Injection Path):** Amended `SPEC-0006` (HEAD `dc4fe9e`, Amendment A1 & §4.1) already froze the desktop's single producer seam: `DataHubBroker` implements `sentinel_core::DataHubPublisher` + `DataHubSubscriber` and exposes `DataHubBroker::publisher(&self) -> BrokerPublisher`, a cheap `Clone + Send + Sync + 'static` handle implementing `DataHubPublisher` (and `DataHubSink` once `SPEC-0011` lands it). `SPEC-0026` **strictly aligns** with that exact seam and creates **zero** alternate broker, ring buffer, or WebView push path.

Module layout: `src/ingest/{mod.rs, publisher.rs, orchestrator.rs, demand.rs, storage_writer.rs, resolver.rs}`.

#### 4.4.1 `HostIngestPublisher` ↔ `BrokerPublisher` End-to-End Seam
```rust
/// Concrete producer sink injected into every `sentinel-providers` connector inside `sentinel-host`.
/// Implements `sentinel_core::DataHubPublisher` (and `sentinel_core::DataHubSink` per SPEC-0011).
#[derive(Clone)]
pub struct HostIngestPublisher { /* bounded mpsc sender + per-(provider, topic) monotonic sequence guard */ }

impl sentinel_core::DataHubPublisher for HostIngestPublisher {
    fn publish(
        &self,
        envelope: sentinel_core::MarketTickEnvelope,
    ) -> impl std::future::Future<Output = Result<(), sentinel_core::CoreError>> + Send;
}
```

1. **Producer-side validation & sequencing (inside `sentinel-host`):**
   - Every `SPEC-0007` streaming connector (generic over `P: DataHubPublisher`) and every batch/polling adapter (`SPEC-0004` Brapi/official, `SPEC-0010` Tiingo IEX/EODHD/SEC/CVM) receives a cloned `HostIngestPublisher`.
   - `HostIngestPublisher::publish` runs `envelope.validate()?` (`SPEC-0011` / `SPEC-0007` §4.0.2: verifies topic family matches payload kind and topic key equals payload instrument/FIGI — Rule **D1**), verifies monotonic `sequence` per `(source_provider, topic)` (rejecting non-monotonic duplicates with `CoreError::InvalidTopic` + counter), and enqueues the envelope onto a bounded `tokio::sync::mpsc` channel (`ingest_queue_capacity`, default `4_096`).
   - **Backpressure policy:** If a downstream desktop connection stalls and the outbound queue fills, `HostIngestPublisher` applies `TopicPolicy::for_topic(&envelope.topic)`:
     - for `MarketQuote`: drops the superseded quote (last-value-wins) and increments `host_dropped_backpressure`;
     - for `MarketBook` / `PredictionBook` / `PerpBook`: drops queued deltas for that topic and emits a `MarketTickPayload::Status(StreamStatusUpdate { state: Resyncing, .. })` with `FreshnessBadge::Stale` so the desktop ring buffer sets `resyncRequired = true` cleanly (`SPEC-0006` §4.2.2) — never silently coalescing book deltas and never growing unbounded RAM.
2. **IPC Forwarding (`FrameKind::DataHubEnvelope`):**
   - `HostIngestPublisher`'s drain task serializes each `MarketTickEnvelope` into a `DataHubEnvelopeDto` (carrying `topic`, `sequence` as decimal string, `received_at_ns` as `i64`, `freshness` badge, `source_provider`, and the typed `MarketTickPayload` variant) and writes a `SHP1` `DataHubEnvelope` frame to every subscribed `Desktop` connection.
3. **Desktop Ingress (`HostDataHubBridge`, `SPEC-0006` A2 — §4.8 item 6):**
   - On the desktop side, `HostDataHubBridge` holds `broker.publisher()` (`BrokerPublisher`), decodes each `SHP1` `DataHubEnvelope` frame back into `sentinel_core::MarketTickEnvelope`, and calls **`broker_publisher.publish(envelope).await`**.
   - From that point onward, **100%** of `SPEC-0006` runs unchanged: `DataHubBroker` validates topic/payload/sequence, coalesces into its bounded per-topic ring buffer (`16 ms` / `8 ms`), runs its `FreshnessPolicy` watchdog, and emits `SNF1` Arrow IPC frames to WebView `Channel`s.
   - `LoopbackProducer` remains restricted strictly to tests, benches, and explicit `cfg(debug_assertions)` offline-dev fallback when no host is attached.

#### 4.4.2 Demand-Driven Provider Orchestration (`src/ingest/demand.rs`, `src/ingest/orchestrator.rs`)
- `DemandTracker` maintains `BTreeMap<DataHubTopic, TopicDemand { ref_count: usize, linger_deadline: Option<Instant> }>`:
  - **`0 → 1` transition:** `ProviderOrchestrator` resolves the owning provider for `topic` using `ProviderRegistry` manifests + `provider_entitlements` in `StateStore` (e.g., `prediction:book:polymarket:*` → Polymarket WS connector; `perp:*:binance:*` → Binance Perps WS; `market:trade:<FIGI>` → Finnhub WS or Brapi 5m poller depending on exchange/asset class; `macro:pit:FRED:*` → FRED/ALFRED TET sync).
  - If the provider requires BYOK (`manifest.byok_required == true`) and either the vault is locked or no key is stored, the orchestrator does **not** retry in a tight loop; it immediately publishes a `DataHubTopic::ProviderHealth(provider_id)` status envelope indicating `MissingCredential` / `VaultLocked` and returns a structured status to the subscriber.
  - **`1 → 0` transition:** starts `unsubscribe_linger_ms` (default 5 s). If no subscriber re-attaches before expiry, the orchestrator unsubscribes the symbol from the active WebSocket/poller and tears down idle connections cleanly.
  - **Connection disconnect cleanup:** if a desktop client disconnects, all its topic refs are automatically decremented so orphaned subscriptions never leak upstream connections or rate-limit quota.
- **Wave 2 / 3 / 4 Provider Coverage & Recorder Coordination:**
  - **Wave 2 (`SPEC-0004`):** `FredAlfred`, `BcbSgs`, `IbgeSidra`, `B3Cotahist`, `Brapi` (all sharing `ProviderRegistry`'s centralized `RateLimiter` instances and one shared `Arc<HttpGateway>`).
  - **Wave 3 (`SPEC-0007`, feature-gated `cfg(sentinel_has_stream)` / optional):** Polymarket, Kalshi, Binance Perps, Hyperliquid Perps, Finnhub WS, plus `Recorder` initialized with `RecorderConfig { parquet_root: storage_config.parquet_root.clone(), .. }` so recorded `stream_*` Zstd/Parquet partitions land directly in `<data_root>/parquet/` without `sentinel-providers` importing `sentinel-storage`.
  - **Wave 4 (`SPEC-0010`, feature-gated `cfg(sentinel_has_global)` / optional):** EODHD, Tiingo, SEC EDGAR (injecting `HostConfig::sec_edgar_user_agent`), CVM Dados Abertos.
- **Canonical Entity Resolution (`src/ingest/resolver.rs` — Rule D1):**
  ```rust
  /// Injected into every `DataProvider::transform_data(raw, resolver.as_ref())`
  /// and exposed read-only via `identity.resolve`.
  pub type SharedEntityResolver = std::sync::Arc<dyn sentinel_core::EntityResolver + Send + Sync>;

  /// Fail-closed default until SPEC-0025 ("Rosetta Stone") merges:
  /// returns `Ok(None)` for vendor tickers (never fabricates a FIGI).
  pub struct CanonicalPassthroughResolver;
  ```
  Once `SPEC-0025` lands, `HostRuntimeBuilder::entity_resolver(resolver)` injects the concrete OpenFIGI/GLEIF/OpenData.org resolver in one place, automatically serving both ingestion normalization and `apps/desktop`'s `resolve_identity` command (`SPEC-0006` §4.5).

#### 4.4.3 Single-Writer Analytical Persistence & Anti-Lock Architecture (`src/ingest/storage_writer.rs`)
- **Zero DuckDB file-lock contention:** `AnalyticalStore::open` in `SPEC-0003` opens `analytical.duckdb` read-write (exclusive OS file lock). Because `apps/desktop` queries Parquet concurrently, `sentinel-host` **NEVER** opens `analytical.duckdb` read-write; it persists ingested `ProviderOutput` batches through **`sentinel_storage::ParquetWriter`** (Cross-Spec Need **SA-9**, §4.8 item 5), which writes immutable content-addressed Parquet partitions under `<data_root>/parquet/` via atomic temp-file + rename inside `spawn_blocking` (identical atomic invariant to `SPEC-0003` and `SPEC-0007`'s recorder):
  - `ProviderOutput::OhlcvBars { figi, bars }` → `write_raw_ohlcv_parquet` (raw OHLCV only, Rule D3; with SA-7 `OhlcvProvenance { source_provider, known_at }`);
  - `ProviderOutput::CorporateActions(events)` → `write_corporate_actions_parquet`;
  - `ProviderOutput::MacroObservations(obs)` → `write_macro_vintages_parquet`;
  - Raw filing/snapshot payloads (SEC/CVM/RTN) → `write_immutable_snapshot` (SHA-256 content-addressed).
- **Zero >1,000-row IPC transfer (Rules S3/D4):** After persisting a batch, `sentinel-host` records the job transition in SQLite `ingestion_jobs` (`StateStore::upsert_ingestion_job`, WAL mode `busy_timeout = 5 s`) and emits a compact `provider:health:<id>` / `DataReady` notification over `SHP1`. The desktop UI then reads the persisted partitions directly as zero-copy Arrow IPC via `SPEC-0006` §4.4 (`fetch_ohlcv_arrow` / `fetch_macro_pit_arrow`).

---

### 4.5 Exact Alignment with `SPEC-0012` Gap G1 — Vault Injection & Out-of-Process LLM Gateway (`src/vault/`, `src/llm/`)

Module layout: `src/vault/{mod.rs, host.rs, credentials.rs}` and `src/llm/{mod.rs, service.rs, budget.rs, audit.rs}`.

#### 4.5.1 Sole Vault Ownership & Zeroize-on-Drop Credential Bridges (`src/vault/`)
```rust
/// Sole holder of the unlocked AES-256-GCM BYOK vault in production (Rule S5).
/// Lock transitions never span `.await` (RwLock read-guard clones `Option<Vault>` and drops immediately).
pub struct VaultHost {
    state: sentinel_storage::StateStore,
    vault: tokio::sync::RwLock<Option<sentinel_storage::Vault>>,
}

impl VaultHost {
    pub fn new(state: sentinel_storage::StateStore) -> Self;
    pub async fn unlock_passphrase(&self, passphrase: sentinel_storage::SecretString) -> Result<(), HostError>;
    pub async fn unlock_key_material(&self, material: sentinel_storage::SecretBytes) -> Result<(), HostError>;
    pub async fn lock(&self); // replaces Some(vault) with None; Zeroizing<[u8; 32]> wipes master key on drop
    pub async fn is_unlocked(&self) -> bool;
    pub async fn put_secret(&self, provider_id: &sentinel_core::ProviderId, key_name: &str, secret: sentinel_storage::SecretString) -> Result<(), HostError>;
    pub async fn delete_secret(&self, provider_id: &sentinel_core::ProviderId, key_name: &str) -> Result<(), HostError>;
    pub async fn list_metadata(&self) -> Result<Vec<sentinel_storage::SecretMetadata>, HostError>;
    /// Internal-only accessor used strictly by `VaultCredentialSource` and `VaultProviderCredentials`.
    /// NEVER exposed over IPC.
    pub(crate) async fn get_secret_internal(
        &self,
        provider_id: &sentinel_core::ProviderId,
        key_name: &str,
    ) -> Result<Option<sentinel_storage::SecretString>, HostError>;
}
```

- **`VaultCredentialSource` (implements `sentinel_llm::CredentialSource` per `SPEC-0012` §4.4):**
  1. Invoked **per LLM request** (no long-lived plaintext cache in `LlmGateway`), so key rotation, deletion, or `vault.lock` takes effect immediately on the next call.
  2. Maps `VaultKeyName { provider_id, key_name }` to a validated `sentinel_core::ProviderId` using the reconciled naming convention (§4.8 item 4: `"llm_<provider>"` matching `[a-z0-9_-]`).
  3. If `VaultHost` is locked, returns `Ok(None)` (causing `LlmGateway` to skip cloud routes with `SkipReason::MissingCredential` while still allowing keyless `Loopback` local models like Ollama/llama.cpp to succeed!).
  4. Copies `sentinel_storage::SecretString::expose_secret()` directly into `sentinel_providers::http::SecretString::new(...)` → `sentinel_llm::ApiKey::from_secret(...)` and immediately drops the storage `SecretString` (both buffers are `Zeroizing<String>`).
  5. For Vertex AI (`key_name == "access_token"`), decodes `{ "token": "...", "expires_at": "<RFC3339>" }` into `sentinel_llm::Credential::BearerToken { token, expires_at }` (zeroizing the intermediate buffer).
- **`VaultProviderCredentials` (feeds `sentinel-providers` BYOK connectors):**
  - Bridges `VaultHost::get_secret_internal(&provider_id, "api_key")` (and Kalshi `"private_key_pem"` / `"key_id"`) into `sentinel_providers::http::SecretString` on connector activation/re-key, immediately zeroizing the storage copy.
  - Because `EgressPolicy::check` runs **before** `CredentialSource::credential` in `SPEC-0012` §4.7, a cloud-denied request (`PrivateDocument`, `PortfolioData`, or `PrivacyMode::LocalOnly`/`Offline`) NEVER even reads the vault!

#### 4.5.2 Out-of-Process LLM Service, Host Budgets & Egress Audit (`src/llm/`)
- **`LlmService`** wraps `sentinel_llm::LlmGateway` (constructed via `LlmGatewayBuilder::new(registry, config).credentials(vault_cred_source).transport(transport).usage_sink(usage_sink).clock(clock).build()?`):
  - **Production transport:** `ReqwestLlmTransport` (`SPEC-0012` §4.6).
  - **Test/CI transport:** `RecordedTransport` / `ScriptedLlmTransport` injected via `HostRuntimeBuilder::llm_transport(...)` — zero live network calls in tests.
- **Host-level Rate & Spend Budgets (`src/llm/budget.rs`):**
  - In addition to `SPEC-0012`'s per-request `BudgetCap` and run-scoped `BudgetLedger`, `LlmService` enforces:
    1. A host-wide daily `BudgetLedger` capped at `HostConfig::llm_daily_budget_micro_usd` (rolls over at UTC midnight via injected `Clock`);
    2. A stricter sub-ledger for `ClientRole::Squant` capped at `HostConfig::llm_squant_daily_budget_micro_usd` (protecting against runaway notebook loops in `sq.ai`, `SPEC-0018` §4.5);
    3. A host-level request-rate token bucket (`llm_max_requests_per_minute`) per client role.
  - Exceeding any host budget rejects the request pre-flight with `LlmErrorClass::BudgetExceeded` and **zero** upstream calls.
- **Data-Class & Egress Enforcement (Final Authority):**
  - `LlmService` accepts `DataClass` (`Synthetic`, `UserConversation`, `PublicDocument`, `PrivateDocument`, `PortfolioData`) from the client, enforces a floor for `ClientRole::Squant` (rejecting `Synthetic` downgrade on `sq.ai` calls — minimum `UserConversation`, or `PortfolioData` whenever sample rows are attached), and delegates to `LlmGateway`'s `EgressPolicy::check(data_class, locality)` as the single authoritative gate.
- **`HostUsageSink` (`src/llm/audit.rs` — implements `sentinel_llm::UsageSink`):**
  - `record(&self, record: LlmCallRecord)` is strictly non-blocking: it performs `try_send` onto a bounded `tokio::sync::mpsc` channel (capacity `1_024`).
  - A background drain task persists every `LlmCallRecord` (call id, timestamp, client role, task, data class, model, model_reported, locality, attempt, fallback_index, outcome, latency_ms, ttft_ms, usage tokens, cost_micro_usd, tag, prompt_fingerprint — and `captured_prompt` ONLY if `PromptCapture::RedactedFull` was explicitly enabled) into SQLite `llm_audit` via `SA-10` (or bounded `0600` JSONL fallback at `<data_root>/host/llm_audit.jsonl` until `SA-10` lands).
  - **Fail-closed audit completeness:** if the audit channel is full or persistence fails, new `llm.stream` / `llm.complete_structured` calls are rejected with `AUDIT_BACKPRESSURE` (retryable) until drained (mirrors `SPEC-0014` §4.10).
- **Exact `SPEC-0018` Alignment (`SquantHostConfig.llm_gateway_endpoint`):**
  - `SPEC-0018` §4.1's `GatewayIpcClient` connects to the exact Windows Named Pipe / Unix Domain Socket served by `sentinel-host`, authenticates with `ClientRole::Squant` + `K_squant`, and maps:
    - `LlmPort::profiles()` → `llm.list_profiles`
    - `LlmPort::stream(req)` → `llm.stream` (`Started` / `TextDelta` → `LlmChunk::Delta`, `Usage` → `LlmChunk::Usage`, `Finished` → `LlmChunk::Done`, `Error` → `LlmChunk::Error`)
    - `LlmPort::cancel(id)` → `llm.cancel`
  - `sq.ai.complete_json` maps directly to `llm.complete_structured`.
  - Python workers NEVER see the pipe/socket path, `K_squant`, or any BYOK key (`SPEC-0009` §4.7).

---

### 4.6 Process Supervision, Lifecycle, Health Heartbeat & Crash Recovery (`src/lifecycle.rs`)

#### 4.6.1 Host-Side Lifecycle & Parent-Death Safety (Zero `unsafe`)
1. **Boot sequence:**
   - Parse CLI → validate `--data-root` & `HostConfig` → read 32-byte `session_token` (`--auth-token-stdin` or `0600` `--auth-token-file`) → open `StateStore` (WAL) & `ParquetWriter` (SA-9) → construct locked `VaultHost`, `ProviderRegistry`, `LlmGateway`, `HostIngestPublisher`, `ProviderOrchestrator` → bind `SHP1` listener (`first_pipe_instance(true)` / `0600` UDS) → emit readiness signal (ready event on stderr structured log + accept loop active).
2. **Cross-platform parent-death watchdog (supervised mode):**
   - After reading the single token line from `stdin`, `sentinel-host` spawns an async `stdin` EOF monitor. If `apps/desktop` exits cleanly or crashes (`SIGKILL` / `TerminateProcess`), the OS closes the pipe write end immediately, `stdin` yields EOF, and `sentinel-host` triggers its graceful shutdown sequence — zero orphaned host processes and zero `unsafe` Win32/libc FFI.
3. **Health heartbeat (`provider:health:host`):**
   - Every `heartbeat_interval_ms` (default `5_000 ms`), the host:
     - emits a `FrameKind::Heartbeat` frame `{ uptime_ms, rss_mb, vault_unlocked, active_subscriptions, active_llm_streams, provider_states }` on every active `Desktop` connection;
     - publishes a canonical `MarketTickEnvelope` on `DataHubTopic::ProviderHealth(ProviderId::new("host")?)` via `HostIngestPublisher` (and publishes per-provider `DataHubTopic::ProviderHealth(<provider_id>)` on every state change).
   - **Desktop staleness cutoff:** If the desktop supervisor observes `> 15_000 ms` (`3 × heartbeat_interval_ms`) without a heartbeat or hits pipe/socket EOF, it transitions host-fed topics to `Stale` (`S`) via `DataHubBroker`'s freshness rules and initiates recovery.
4. **Graceful shutdown (bounded `shutdown_grace_ms = 5_000 ms`):**
   - Triggered by `SIGINT`/`SIGTERM`, `host.shutdown` (`Desktop`/`Admin`), or `stdin` EOF (`supervised`).
   - Ordered teardown:
     1. Stop accepting new IPC connections and reject new requests with `HOST_SHUTTING_DOWN`.
     2. Cancel all active `ProviderOrchestrator` tasks and flush `SPEC-0007` `Recorder` open Parquet buffers cleanly (atomic temp+rename — zero corrupt Parquet files).
     3. Abort in-flight `LlmGateway` futures (dropping `reqwest` streams and settling `BudgetLedger` reservations).
     4. Drain `HostUsageSink` audit channel (bounded 2 s wait).
     5. Call `vault_host.lock().await` (zeroizing the master key in memory) and zeroize `session_token` + derived `K_*` sub-keys.
     6. Remove Unix domain socket file (if Unix) and exit with code `0`.

#### 4.6.2 Desktop Supervisor Recovery Contract (Implemented in `SPEC-0006` A2, Tested in `sentinel-host` Harness)
- **Restart backoff:** `250 ms → 500 ms → 1_000 ms → 2_000 ms → 5_000 ms → 10_000 ms` (±20% jitter).
- **Circuit breaker:** **5 crashes within 60 s** transitions supervisor state to `Faulted` (stops automatic restart loop; surfaces recoverable banner; local read-only Parquet/DuckDB queries and SQuant local compute continue unaffected). Staying healthy for ≥ `60 s` resets the crash counter.
- **Re-sync & security on restart:** On restart, the supervisor generates a **fresh** 256-bit `session_token` and replays active `DataHubBroker` subscriptions (`datahub.subscribe`) to restore live streams. Because plaintext passphrases are NEVER cached on disk or in desktop memory, `vault_unlocked` resets to `false` after a crash until the user unlocks again.

---

### 4.7 Crate Dependencies & License Hygiene (Rule S6)

All dependencies in `crates/sentinel-host/Cargo.toml` MUST pass the unchanged `deny.toml`, use `jiff` 1.x (never `chrono`), and declare **zero** direct HTTP client, HTTP server, DB driver, or Tauri/UI crates:

| Crate | Version / Source | License | Purpose |
|---|---|---|---|
| `sentinel-core` | workspace | — | Canonical domain types, `DataHubTopic`, `DataHubPublisher`, `EntityResolver` |
| `sentinel-storage` | workspace | — | `Vault`, `StateStore`, `ParquetWriter` (SA-9), `StorageConfig` |
| `sentinel-providers` | workspace / `path = "../sentinel-providers"` | — | `ProviderRegistry`, `HttpGateway`, `SecretString`, Wave 2/3/4 connectors |
| `sentinel-llm` | workspace / `path = "../sentinel-llm"` | — | `LlmGateway`, `CredentialSource`, `UsageSink`, `ModelRegistry`, `RoutingConfig` |
| `tokio` | `1.54` (`rt-multi-thread`, `macros`, `net`, `io-util`, `sync`, `time`, `signal`) | MIT | Async runtime, Named Pipes / Unix Domain Sockets, signals |
| `futures-util` | `0.3` (`std`) | MIT OR Apache-2.0 | Driving `LlmStream` (`StreamExt`) |
| `serde` / `serde_json` | workspace | MIT OR Apache-2.0 | `SHP1` control DTOs |
| `sonic-rs` | `0.5` | Apache-2.0 | Fast JSON parsing for `SHP1` hot frames |
| `toml` | `1.2.3` | MIT OR Apache-2.0 | `host.toml` configuration |
| `jiff` | `1.1` (`default-features = false`, `std`, `serde`) | Unlicense OR MIT | Timestamps, UTC midnight budget rollover (never `chrono`) |
| `sha2` | `0.11.3` | MIT OR Apache-2.0 | HMAC-SHA256 mutual handshake & sub-key derivation |
| `hmac` | `0.12` | MIT OR Apache-2.0 | Constant-time MAC verification for `SHP1` handshake |
| `subtle` | `2.6` | BSD-3-Clause | Constant-time equality checks |
| `zeroize` | `1.9` (`derive`) | Apache-2.0 OR MIT | Zeroize-on-drop session tokens, sub-keys, temporary secret buffers |
| `getrandom` | `0.3` | MIT OR Apache-2.0 | Cryptographic nonces for `SHP1` mutual challenge-response |
| `hex` | `0.4` | MIT OR Apache-2.0 | Hex encoding/decoding of nonces, MACs, session tokens |
| `thiserror` | `2.0.21` | MIT OR Apache-2.0 | Typed `HostError` |
| `tracing` / `tracing-subscriber` | `0.1.44` / `0.3.23` (`env-filter`, `fmt`) | MIT | Structured redacted stderr telemetry |
| *dev:* `tempfile`, `criterion` | `3`, `0.8.2` | MIT / Apache-2.0 | Temp data roots, `SHP1` & ingest latency benches |

*(Note: verify `hmac` major compatibility with `sha2 0.11` at implementation time — if `hmac 0.13` pairs with `sha2 0.11`, pin the matching release passing `deny.toml` or implement RFC 2104 HMAC-SHA256 in 25 lines of safe Rust over `sha2` + `subtle` with zero extra crate.)*

---

### 4.8 Cross-Spec Needs (Pre-Flight & Integration Amendments — NOT Owned by `SPEC-0026`)

Because `SPEC-0026`'s Ownership Boundary is strictly closed to `crates/sentinel-host/**`, the following prerequisite and integration edits belong to the **Architect**, **`SPEC-0011`**, **`SPEC-0003` A2**, **`SPEC-0006` A2**, **`SPEC-0012` A1**, and **`SPEC-0025`**:

1. **Closed Workspace Map Governance (`/AGENTS.md` §2 + `crates/sentinel-host/AGENTS.md` — Architect + Human ADR):**
   - Authorize `crates/sentinel-host/` in `/AGENTS.md` §2 as Sentinel's out-of-process composition host runtime (closing Open Risk `R2` and Gap `G1`).
   - Author `crates/sentinel-host/AGENTS.md` documenting its role as sole vault holder, zero UI/Tauri imports, zero direct HTTP/DB declarations, and zero TCP listeners.
2. **Root `Cargo.toml` (`SPEC-0011` — Architect):**
   - Add `"crates/sentinel-host"` to `[workspace].members`.
   - Do **NOT** add `sentinel-host` to `[workspace.dependencies]` (no workspace crate may ever depend on it).
   - Ensure `sentinel-providers` and `sentinel-llm` are declared in `[workspace.dependencies]` (or consumed by relative path).
3. **Rule S1 Dependency Gate (`tools/check_deps.py` — `SPEC-0011` / Architect; DO NOT edit inside `SPEC-0026`):**
   - Add `"sentinel-host"` to `WORKSPACE_CRATES` (alongside `sentinel-squant`, `sentinel-llm`, `sentinel-mcp`, `sentinel-extract`).
   - Add `HTTP_SERVERS = frozenset({"axum", "actix-web", "warp", "tiny_http", "poem", "salvo"})` (also required by `SPEC-0014` §4.1).
   - Add the exact `RULES` entry for `"sentinel-host"`:
     ```python
     "sentinel-host": Rule(
         frozenset({"sentinel-core", "sentinel-storage", "sentinel-providers", "sentinel-llm"}),
         UI_CRATES | HTTP_SERVERS,
     ),
     ```
     *(If `tools/check_deps.py` gains an optional `forbidden_direct_external` field on `Rule` — shared with `SPEC-0013`'s `sentinel-extract` — set `forbidden_direct_external=HTTP_CLIENTS | DB_DRIVERS` for `"sentinel-host"` so direct `reqwest`/`hyper`/`ureq`/`duckdb`/`rusqlite` declarations fail `check_direct` while transitive use stays encapsulated inside `sentinel-providers`, `sentinel-llm`, and `sentinel-storage`. Until that field exists, `SPEC-0026` enforces the direct-dep ban with its own `Cargo.toml` test in §7.)*
   - Add self-test cases in `tools/check_deps.py` proving: (a) `sentinel-desktop -> sentinel-host` is rejected; (b) `sentinel-squant -> sentinel-host` is rejected; (c) `sentinel-host -> tauri` is rejected; (d) `sentinel-host -> axum` is rejected.
4. **Core & `SPEC-0012` VaultKeyName Reconciliation (`SPEC-0011` + `SPEC-0012` A1 — CRITICAL):**
   - `sentinel_core::ProviderId::new` (`crates/sentinel-core/src/provider.rs`) currently accepts `[a-z0-9_-]` (no dot `.`), whereas `SPEC-0012` §4.3–§4.4 uses `vault_key = { provider_id = "llm.anthropic", key_name = "api_key" }` (contains `.`) and `sentinel_storage::Vault::get_secret` takes `&sentinel_core::ProviderId`.
   - **Recommended resolution (Architect):** Amend `SPEC-0012` §4.3/§4.4 manifests to use underscore prefix `provider_id = "llm_anthropic"` / `"llm_openai"` / `"llm_gemini"` / `"llm_vertex_gemini"` / `"llm_openrouter"` so every vault key is already a valid `ProviderId` with zero core syntax change (alternative: permit `.` in `ProviderId` in `SPEC-0011`). `SPEC-0026` consumes the agreed canonical convention identically in `VaultCredentialSource` and `vault.put_secret`.
   - Also ensure `SPEC-0011` lands `SPEC-0007` §4.0 core types (`VenueInstrumentKey`, extended `DataHubTopic`, extended `MarketTickPayload`, `MarketTickEnvelope::validate()`, `DataHubSink`).
5. **Storage Amendments (`SPEC-0003` Amendment A2 — Pre-Flight):**
   - **SA-1 (`AnalyticalReader`, shared with `SPEC-0014`):** lock-free in-memory DuckDB reader over immutable Parquet so `apps/desktop` and `sentinel-mcp` never contend on `analytical.duckdb`.
   - **SA-9 (`ParquetWriter`, NEW — Hard Pre-Flight):** expose `sentinel_storage::ParquetWriter::new(parquet_root: PathBuf)` wrapping the existing Parquet partition writers (`write_raw_ohlcv_parquet`, `write_corporate_actions_parquet`, `write_macro_vintages_parquet`, `write_extracted_kpis_parquet`, `write_immutable_snapshot`) without opening `analytical.duckdb`, guaranteeing zero DuckDB file-lock conflicts between `sentinel-host` and `apps/desktop`.
   - **SA-10 (`migrations/0003_llm_audit.sql`, NEW — Soft Pre-Flight):** SQLite table `llm_audit` + `StateStore::append_llm_audit(&LlmAuditRecord)` + `StateStore::llm_spend_micro_usd_since(role, since)` for persistent `HostUsageSink` audit & daily spend ceilings (soft: `SPEC-0026` falls back cleanly to `0600` JSONL `<data_root>/host/llm_audit.jsonl` until SA-10 merges).
6. **Desktop Shell Supervisor & `HostDataHubBridge` (`SPEC-0006` Amendment A2 / Follow-up Desktop Spec):**
   - Add `apps/desktop/src-tauri/src/host/` implementing:
     - child-process launcher/supervisor for `sentinel-host serve --mode supervised --auth-token-stdin` with exponential backoff + 5-in-60s circuit breaker;
     - `SHP1` client (`tokio` Named Pipe / `UnixStream`, zero HTTP crates) authenticating as `ClientRole::Desktop`;
     - `HostDataHubBridge` feeding decoded `MarketTickEnvelope`s straight into `DataHubBroker::publisher()` (`BrokerPublisher`) and forwarding `0 → 1` / `1 → 0` topic demand;
     - `HostEntityResolverClient` plugging into `AppState`'s `Arc<dyn EntityResolver + Send + Sync>` (`SPEC-0006` §4.3);
     - populating `SquantHostConfig.llm_gateway_endpoint` + `K_squant` (`SPEC-0015` §4.9 / `SPEC-0018` §4.1).
7. **Entity Resolution Service (`SPEC-0025`, Closes Open Risk R1 — Soft Integration):**
   - Plugs its concrete `EntityResolver` implementation into `HostRuntimeBuilder::entity_resolver(...)`, replacing `CanonicalPassthroughResolver` with zero changes to `SHP1` or `apps/desktop`.

---

## 5. Performance & RAM Budget

All host-path budgets are measured offline in `crates/sentinel-host/benches/host_ipc_bench.rs` (Criterion) over real OS local IPC (Named Pipe on Windows / Unix Domain Socket on Linux/macOS) with `RecordedTransport` / synthetic producers. Regressions exceeding **`+10%`** against the first recorded baseline fail review.

- **`SHP1` envelope push latency (`HostIngestPublisher::publish` → OS local IPC → mock `BrokerPublisher::publish`):** **< 0.25 ms p95** for single `QuoteSnapshot` / `OrderBookDelta` frames at **500 ticks/s** across 12 canonical topics (leaves >96% of `SPEC-0006`'s `8.33 ms` / `16.67 ms` UI budget untouched).
- **Sustained ingest throughput:** **≥ 5,000 envelopes/s** over a single `SHP1` connection with zero heap growth under backpressure.
- **Mutual handshake latency (`Hello` → `Ready`):** **< 5 ms p95**; cold host startup to `SHP1` listening (excluding Argon2id vault unlock): **< 50 ms**.
- **Vault credential lookup overhead (per LLM call, AES-256-GCM decrypt + `Zeroizing` bridge):** **< 0.5 ms p95** (aligned with `SPEC-0003` `vault_roundtrip` baseline of `0.105 ms p95`).
- **LLM proxy streaming overhead (excluding upstream network, `ScriptedLlmTransport` → `LlmGateway` → `SHP1` → `Squant` client):** **< 1.5 ms p95** before first token (within `SPEC-0018`'s `< 50 ms` SQuant budget and `< 2 ms` `sq.ai` host round-trip budget).
- **RAM budget (part of Sentinel's 1,500 MB aggregate operational SLA):**
  - Idle `sentinel-host` RSS (locked vault, 0 active streams): **< 35 MB**.
  - Active `sentinel-host` RSS (12 live streaming topics + `LlmGateway` + `ParquetWriter` + bounded 4,096-envelope ingest queue): **< 96 MB**.
- **Graceful shutdown:** **< 5,000 ms** hard ceiling (target **< 500 ms** idle/normal).

---

## 6. Deterministic Verification Commands

Run every command from the worktree root and record literal outputs in `.sentinel/handoff.json` (schema `.sentinel/handoff-template.json`):

```bash
cargo check --workspace --all-targets
cargo clippy --workspace --all-targets -- -D warnings
HTTP_PROXY=http://127.0.0.1:9 HTTPS_PROXY=http://127.0.0.1:9 NO_PROXY=127.0.0.1,localhost cargo test -p sentinel-host
cargo bench -p sentinel-host --no-run
cargo bench -p sentinel-host --bench host_ipc_bench
cargo tree -p sentinel-host -e normal -i tauri ; cargo tree -p sentinel-host -e normal -i axum ; cargo tree -p sentinel-host -e normal -i aws-lc-rs ; cargo tree -p sentinel-host -e normal -i webpki-roots ; cargo tree -p sentinel-host -e normal -i chrono
cargo deny check
python3 tools/check_deps.py --self-test
python3 tools/check_deps.py
python3 -c "import pathlib, re; toml=pathlib.Path('crates/sentinel-host/Cargo.toml').read_text(encoding='utf-8'); bad=re.findall(r'(?m)^(reqwest|hyper|ureq|tokio-tungstenite|duckdb|rusqlite|tauri|tauri-specta|axum|actix-web|warp|chrono)\s*=', toml); assert not bad, f'DIRECT_FORBIDDEN_DEP:{bad}'; print('HOST_CARGO_TOML_CLEAN_OK')"
python3 -c "import pathlib, re; bad=[str(p) for p in pathlib.Path('crates/sentinel-host/src').rglob('*.rs') if re.search(r'\b(TcpListener|TcpStream|unsafe\s*\{|println!\s*\(|eprintln!\s*\(|dbg!\s*\()', p.read_text(encoding='utf-8'))]; assert not bad, f'HOST_HYGIENE:{bad}'; print('HOST_SRC_HYGIENE_OK')"
python3 -c "import pathlib; bad=[str(p) for p in pathlib.Path('crates/sentinel-host').rglob('provider.toml')]; assert not bad, f'STRAY_PROVIDER_TOML:{bad}'; print('HOST_NO_PROVIDER_TOML_OK')"
python3 tools/sentinel_progress.py --local
git checkout -- docs/progress.json docs/history.jsonl docs/progress.html 2>/dev/null || true
git diff --name-only origin/main...HEAD
```

*(Each of the five `cargo tree -i` invocations MUST report that the package is not found in the dependency graph.)*

---

## 7. Binary Acceptance Criteria

Every criterion MUST evaluate unambiguously to PASS or FAIL:

- [ ] **Rule S1 & Dependency Isolation:** `python3 tools/check_deps.py` (and `--self-test`) exits `0`. `crates/sentinel-host/Cargo.toml` declares **zero** direct HTTP client (`reqwest`, `hyper`, `ureq`, `tokio-tungstenite`), HTTP server (`axum`, `actix-web`, `warp`, `tiny_http`, `poem`, `salvo`), DB driver (`duckdb`, `rusqlite`), Tauri/UI, or `chrono` dependencies. `cargo tree -p sentinel-host` contains zero `tauri`, `axum`, `aws-lc-rs`, `webpki-roots`, or `chrono`. Zero other workspace crates depend on `sentinel-host`.
- [ ] **OS Local IPC & Mutual Auth (`SHP1`):**
  - Integration tests exercise real OS transport (Named Pipe on Windows / Unix Domain Socket with verified `0600` perms inside `0700` dir on Unix).
  - Mutual HMAC-SHA256 handshake succeeds with valid `K_desktop` / `K_squant`; fails closed on wrong token, tampered `host_mac`, tampered `client_mac`, unknown role, or handshake > 5 s.
  - Malformed `SHP1` magic, unsupported version, non-zero flags, or `payload_len > 4 MiB` immediately closes the connection and increments `ipc_protocol_errors`.
  - Golden byte fixture test verifies exact 20-byte `SHP1` header serialization/deserialization.
- [ ] **RBAC Isolation (`ClientRole::Squant` vs `ClientRole::Desktop`):**
  - A client authenticated with `K_squant` succeeds on `health.ping`, `llm.list_profiles`, `llm.plan`, `llm.stream`, `llm.complete_structured`, and `llm.cancel` (own requests only).
  - The same `K_squant` client receives `FORBIDDEN_ROLE` on `vault.unlock`, `vault.lock`, `vault.put_secret`, `vault.delete_secret`, `vault.list_metadata`, `datahub.subscribe`, `provider.trigger_sync`, `llm.update_config`, and `host.shutdown`.
- [ ] **Single `SPEC-0006` Producer Seam (NO Second Path):**
  - End-to-end offline test connects a `HostIngestPublisher` (driving a generic `P: DataHubPublisher` test connector) over `SHP1` into a mock `BrokerPublisher` implementing `sentinel_core::DataHubPublisher`, proving all canonical `DataHubTopic` families arrive validated with monotonic sequences.
  - Raw vendor topics (e.g. `market:quote:AAPL`), payload/topic mismatches, and out-of-order sequences are rejected before emission.
  - Under simulated consumer backpressure, quote topics drop superseded quotes while book topics emit `Status(Resyncing)` + `Stale` (never silently coalescing book deltas, bounded memory).
  - Demand forwarding test proves `0 → 1` activates the connector and `1 → 0` deactivates it only after `unsubscribe_linger_ms` (and re-subscribe during linger cancels teardown).
- [ ] **Single-Writer Parquet Persistence & Anti-Lock:**
  - Offline TET sync test persists OHLCV, corporate actions, and macro vintages via `ParquetWriter` (SA-9) while a concurrent `AnalyticalReader` (SA-1) scans the same `parquet_root` with zero lock errors, and emits only a compact health/ready notification over `SHP1` (zero >1,000-row JSON payloads).
  - `EntityResolver` test proves `CanonicalPassthroughResolver` resolves canonical FIGIs and returns `Ok(None)` for unknown tickers without inventing a FIGI; a test double proves custom `SPEC-0025` resolvers inject cleanly.
- [ ] **BYOK Vault Ownership & `SPEC-0012` Gap G1 Closure:**
  - `VaultHost` unlocks via passphrase/key material, stores/lists metadata/deletes secrets, and on `vault.lock` drops the `Vault` so subsequent BYOK LLM calls skip cloud targets with `MissingCredential` while `Loopback` local models remain callable.
  - `VaultCredentialSource` fetches keys per call (rotating a key in `VaultHost` takes effect on the very next `ScriptedLlmTransport` call without restarting `LlmGateway`).
  - With `EgressPolicy` denying `PrivateDocument` to cloud, `LlmService` returns `NoEligibleRoute` / `EgressDenied` with **zero** vault lookups and **zero** transport calls.
  - Host daily budget cap (`llm_squant_daily_budget_micro_usd`) rejects excess `Squant` calls pre-flight with `BudgetExceeded` and zero transport calls.
  - `HostUsageSink` persists an audit record for every call and fails closed (`AUDIT_BACKPRESSURE`) when the bounded channel is saturated.
- [ ] **Secret Redaction & Zero Leaks (Rule S5):**
  - Full integration run with `tracing-subscriber` capturing all log levels (`TRACE`–`ERROR`), every `SHP1` response/error frame, and every persisted `llm_audit` record contains **zero** occurrences of planted canary values (`CANARY-VAULT-PASS-99`, `CANARY-API-KEY-88`, `CANARY-SESSION-TOK-77`).
  - `sentinel-host serve` rejects `--auth-token-file` with world/group-readable permissions on Unix (exit code `2`) and accepts zero secrets via CLI flags or environment variables.
- [ ] **Lifecycle, Heartbeat & Graceful Shutdown:**
  - `provider:health:host` heartbeat arrives on schedule (`heartbeat_interval_ms`) under `tokio::time::pause()`.
  - Closing `stdin` in `--mode supervised` triggers clean graceful shutdown within `< 5 s`, flushing open recorder/audit buffers, unlinking any Unix socket, and exiting `0`.
  - Zero `unsafe` blocks, zero `.unwrap()`, `.expect()`, `println!`, `eprintln!`, `dbg!`, `TcpListener`/`TcpStream`, or locks held across `.await` in `crates/sentinel-host/src/**`.
- [ ] **Budgets & Clean Hygiene:**
  - §5 Criterion benchmarks compile and measured values meet every latency/throughput/RAM ceiling with literal outputs pasted into `.sentinel/handoff.json`.
  - Full test suite passes under the blackhole proxy (`HTTP_PROXY`/`HTTPS_PROXY=http://127.0.0.1:9`) with zero live network calls.
  - All commands in Section 6 exit with code `0` and literal outputs are recorded in `.sentinel/handoff.json`.
  - `git diff --name-only origin/main...HEAD` contains zero files outside Section 2 (`Scope & Ownership Boundary`), and zero unrelated auto-formatter churn.

---

## Open Questions / ADR Decisions for Human Sign-Off (defaults applied until answered)

- **Q1 — Closed Workspace Map ADR (`/AGENTS.md` §2):** Placing the composition host binary at `crates/sentinel-host/` mirrors `crates/sentinel-mcp/` (`SPEC-0014`) rather than introducing a second top-level `apps/host/` directory. *Recommendation:* approve `crates/sentinel-host/` in `/AGENTS.md` §2.
- **Q2 — `ProviderId` vs `SPEC-0012` Vault Key Prefix (§4.8 item 4):** `ProviderId` currently rejects dots (`.`), while `SPEC-0012` uses `"llm.anthropic"`. *Recommendation:* amend `SPEC-0012` manifests & §4.4 to `"llm_anthropic"` / `"llm_openai"` / `"llm_gemini"` / `"llm_vertex_gemini"` / `"llm_openrouter"` so `sentinel_core::ProviderId` stays unchanged.
- **Q3 — Windows Named Pipe DACL Hardening under `unsafe_code = "deny"`:** On Windows, `tokio::net::windows::named_pipe::ServerOptions` exposes `first_pipe_instance(true)` and `reject_remote_clients(true)` safely, while custom Win32 `SECURITY_ATTRIBUTES` DACL binding is `unsafe`. *Recommendation:* ship v1 100% safe using `first_pipe_instance(true)` + `reject_remote_clients(true)` + mandatory 256-bit mutual HMAC-SHA256 handshake (cryptographically blocks unauthorized local processes); revisit OS-level owner-only DACL only if a small audited safe wrapper crate is approved in `deny.toml`.
- **Q4 — Default Host Daily LLM Spend Ceilings:** Proposed defaults are `$25.00/day` host-wide and `$5.00/day` for `ClientRole::Squant` (`sq.ai`), user-configurable in `host.toml`. *Recommendation:* accept.
