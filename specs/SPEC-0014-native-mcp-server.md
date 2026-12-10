# SPEC-0014: Native MCP Server — Read-Only, Point-in-Time, Provenance-Carrying Catalog for BYOK AI Agents (`sentinel-mcp`)

- **Spec ID:** `SPEC-0014`
- **Status:** `Draft`
- **Execution Wave:** `Wave 5 (Parallel — with SPEC-0012 and the SQuant Specs)`
- **Model Routing (Implementer):** `Claude Opus 5.5`
- **Model Routing (Reviewer):** `Antigravity Gemini 4 Neon (clean context)`
- **Depends On:** `SPEC-0001`, `SPEC-0002`, `SPEC-0003` (+ the storage amendment requests **SA-1, SA-2, SA-6, SA-7, SA-8** in §4.11, which MUST be merged in the Wave 5 pre-flight), `SPEC-0011` (crate scaffold, workspace member, S1 row). Soft dependencies, served fail-closed until they land: `SPEC-0007` (prediction-market recorder schema, SA-5), `SPEC-0013` (bitemporal KPI rows, SA-3), and the unspecced entity-master store (SA-4).
- **Target Subsystem(s):** `crates/sentinel-mcp` (new binary crate `sentinel-mcp`)
- **Branch / Worktree Convention:** `feat/spec-0014-native-mcp-server`
- **Architectural References:** `docs/architecture/01-data-architecture-and-sources.md` §7.6 ("Servidor MCP Nativo e Ponte Analítica Zero-Copy"), `docs/architecture/02-engineering-governance-and-ui.md` (domain 7, command `MCP`), `specs/SPEC-0002-core-domain-and-contracts.md`, `specs/SPEC-0003-storage-duckdb-byok.md`

---

> **Amendment (number assigned at merge; 2026-12-10, PersonalBB parity batch X, branch `feat/parity-batch-x`):** `MCP` ships as a thin bridge, not the §4 storage-reading server. Deviations from the body, which is not edited.
> - **Bridge, not storage.** The host owns the DuckDB writer lock (SPEC-0026), so `sentinel-mcp` (stdio, hand-rolled JSON-RPC 2.0, no `rmcp`, no network crates) reads nothing itself: each `tools/call` is one SHP1 `mcp.read` call to the running host, authenticated as the **Squant** role with a per-session key from `<data_root>/mcp/bridge.json` (written only while the bridge is on; never the session token; removed on disable and shutdown).
> - **Ops.** `mcp.read` (Desktop + Squant): a closed list of 11 read-only tools (`MCP_TOOLS` in `sentinel-core/src/mcp_wire.rs`) mapped onto existing host read ops at `as_of` = now (D3); company kinds exclude personal estimates; caps 60/min, 2000/day; 512 KiB result cap; results carry `content_trust: "untrusted_data"`. `mcp.manage` (Desktop only): status / enable / disable. Off by default; the log keeps tool, outcome, ms and bytes, never argument values.
> - **Not built:** SA-1…SA-8 storage requests, the `mcp_audit` table, exports, licence withholding per row, cancellation and the §5 benches. Tests: `sentinel-host/tests/mcp_x.rs` (`cmd_mcp_*`), `sentinel-mcp/tests/{bin_smoke,client_handshake}.rs`. UI: `widgets/mcp/` (toggle, client config snippet, tools, call log).

## 1. Goal

Ship `sentinel-mcp`, a standalone Rust binary that speaks the **Model Context Protocol over stdio**, so that any AI agent the user connects with their own key (Claude Desktop/Code, OpenAI Agents SDK, Gemini CLI/Antigravity, local agents) can query Sentinel's **local** data directly.

The server exposes the catalog that `docs/architecture/01` §7.6 describes:
- bitemporal macro series;
- normalized prices with point-in-time corporate-action adjustment;
- prediction-market book snapshots;
- audited KPIs.

It does this through a closed set of **typed, read-only, `as_of`-mandatory tools**. It accepts no free-form SQL and never opens the BYOK vault.

Every answer carries **provenance**: source provider, `known_at`, `vintage_id`, a D5 freshness badge, licence notes and a dataset fingerprint. Every answer respects S3/D4: at most 1,000 JSON rows per page, summary by default, and a binary Parquet/Arrow export for anything larger. Every call is **rate-limited** and **audit-logged** to SQLite.

When this Spec is complete, all of the following hold:
- an in-process MCP client and a real subprocess-over-stdio client pass schema-conformance, golden-transcript, look-ahead and fuzz suites fully offline;
- `python3 tools/check_deps.py` proves the crate reaches no provider, LLM, desktop or HTTP crate;
- the `MCP` command (domain 7) is promoted to `Implemented` for the server side.

---

## 2. Scope & Ownership Boundary

The implementing agent is authorized to create or modify **ONLY** the paths listed below, inside an isolated Git Worktree. This Spec runs in parallel with:
- `SPEC-0012`, which owns `crates/sentinel-llm/**`;
- the SQuant Specs, which own `crates/sentinel-squant/**`, `python/squant/**` and `apps/desktop/src/squant/**`.

The boundaries are 100% disjoint. Touching any file outside this closed list is a blocking violation.

### Authorized Paths (Closed List)
- `crates/sentinel-mcp/Cargo.toml` *(the skeleton is created by `SPEC-0011`; this Spec fills it)*
- `crates/sentinel-mcp/src/**` *(library + `src/main.rs` binary + `src/policy/provider_terms.toml`)*
- `crates/sentinel-mcp/tests/**` *(harness, fixtures builder, golden transcripts under `tests/golden/`)*
- `crates/sentinel-mcp/benches/**`

### Protected / Read-Only Paths
- `/AGENTS.md`, `/CLAUDE.md`, `crates/*/AGENTS.md`, `apps/desktop/AGENTS.md`
- `Cargo.toml`, `Cargo.lock`, `deny.toml`, `rust-toolchain.toml`
- `crates/sentinel-core/**` *(including `src/registry.rs`; the `MCP` status promotion is an Architect edit, see §7)*, `crates/sentinel-storage/**` *(the storage APIs this Spec needs are amendment requests in §4.11 and are NOT owned here)*, `crates/sentinel-providers/**`, `crates/sentinel-squant/**`, `crates/sentinel-llm/**`, `crates/sentinel-extract/**`, `apps/desktop/**`, `python/**`, `tools/**`
- `docs/architecture/**`, `docs/progress.json`, `docs/history.jsonl`, `docs/progress.html`
- `specs/**`, `.sentinel/**`

> **Parallel Worktree Hygiene:** Do NOT commit `Cargo.lock` or `docs/progress.*` inside this Wave 5 branch. `SPEC-0014` runs concurrently with `SPEC-0012` and the SQuant Specs. The Architect reconciles the lockfile centrally on `main` at the Wave 5 merge.
>
> **Pre-flight gate:** the implementer MUST verify before writing code that:
> - `crates/sentinel-mcp` is a workspace member (`SPEC-0011`);
> - `tools/check_deps.py` contains the `sentinel-mcp` row from §4.1;
> - SA-1, SA-2, SA-6, SA-7 and SA-8 are present on `main`.
>
> If any of these is missing, the implementer stops and reports `BLOCKED: pre-flight` instead of reaching into protected paths.

---

## 3. Out of Scope

- **Streamable HTTP transport (decided: excluded from this Spec).** All target clients launch local servers over stdio, so stdio alone delivers the feature. HTTP would add four costs:
  - it requires `hyper`/`axum`, and `hyper` is in the S1 forbidden set `HTTP_CLIENTS` of `tools/check_deps.py`;
  - it opens a DNS-rebinding/`Origin` attack surface on loopback;
  - it would force the process to read the vault for a bearer token, which is a new S5 surface;
  - the transport was just reshaped by the `2026-07-28` revision, which removed `Mcp-Session-Id` and SSE resumability.

  A follow-up Spec may add HTTP under these preconditions:
  - a `sentinel-mcp-http` feature or crate;
  - a bind to `127.0.0.1` only;
  - `Origin` validation;
  - a per-session token stored in the SPEC-0003 vault;
  - a refined S1 row that distinguishes HTTP **servers** from HTTP **clients**.
- **Write tools of any kind.** No tool mutates DuckDB, Parquet, SQLite state, watchlists, layouts or the vault. The only files the server writes are:
  - user-requested export artifacts under `<data_root>/mcp/exports/` (outside `parquet_root`, never read back by storage);
  - audit rows through SA-8.
- **Free-form SQL or any query language** (decision and justification in §4.6).
- **MCP client features:** Sampling, Roots, Logging (all deprecated in `2026-07-28`), Elicitation/MRTR `input_required`, the Tasks extension, and `subscriptions/listen` change streams.
- **Desktop UI for the `MCP` command** (status panel, audit viewer, client-config wizard). Any such panel needs both `apps/desktop/src-tauri/src/**` commands (the SPEC-0006 lineage) and a WebView view. It is NOT part of Wave 5. A future Spec must place it in a disjoint path such as `apps/desktop/src/mcp/**`.
- **Workspace composition via MCP** (`02-engineering-governance-and-ui.md`: "`?monte workspace...` invoca o servidor MCP para abrir painéis"). This is a write/UI-control capability, deferred.
- **Ingestion or entity resolution.** The server queries only what storage already holds and never calls OpenFIGI, GLEIF or any vendor. It depends on no LLM: `sentinel-llm` is forbidden by S1.
- **Live DataHub subscriptions** (`market:quote:*` streams). v1 serves stored snapshots only.

---

## 4. Contracts & Types

`sentinel-mcp` obeys the following rules:
- **S1:** its internal dependencies are ONLY `sentinel-core` and `sentinel-storage`.
- **S2:** every DuckDB/SQLite call runs through `sentinel-storage`'s `spawn_blocking` reader. There is no `.unwrap()`/`.expect()` and no lock held across `.await`.
- **S3/D4:** at most 1,000 JSON rows per tool result; larger sets go to binary export.
- **S5:** zero secret or path leaks, and stdout is reserved for MCP frames.
- **S6:** every licence passes the unchanged `deny.toml`.
- **D3:** `as_of` is mandatory on every data tool and is applied at the SQL level.
- **D5:** every result carries a freshness badge and provenance, and KPIs carry hash, quote, page and review state.

### 4.1 Process Model, CLI & S1 Position

- **Binary:** `sentinel-mcp` (`[[bin]] name = "sentinel-mcp", path = "src/main.rs"`) plus a library target `sentinel_mcp`, which the in-process test harness uses.
- **Transport:** MCP **stdio** only. The server reads newline-delimited JSON-RPC from stdin and writes MCP messages only to stdout. It exits `0` when stdin reaches EOF, which is the spec's graceful shutdown. Diagnostics go to **stderr** through `tracing-subscriber` (the stdio binding allows stderr logging). The workspace lints `print_stdout`/`print_stderr` stay `deny`. The only stdout writer is the rmcp stdio transport and, for the `config-snippet` subcommand, a single `std::io::Write` call.
- **CLI:** parsed by hand from `std::env::args_os`, with no CLI crate.
  ```text
  sentinel-mcp [serve] --data-root <DIR>
               [--ack-provider-terms <provider_id>[,<provider_id>...]]
               [--exports on|off]            (default: on)
               [--duckdb-memory-mb <N>]      (default: 128; range 32..=512)
               [--reader-pool <N>]           (default: 2; range 1..=4)
               [--log-level error|warn|info|debug]  (default: warn)
  sentinel-mcp config-snippet --client claude-desktop|claude-code|openai-agents|gemini-cli|antigravity --data-root <DIR>
  sentinel-mcp --version
  ```
  - `--data-root` is mandatory. `SENTINEL_DATA_ROOT` is the only environment fallback; every other variable is ignored and never logged.
  - The root is canonicalized and must be an existing directory containing `parquet/`, or the process exits `2`.
  - `config-snippet` prints a JSON `mcpServers` block (`command` + `args`) for the named client, with the absolute binary path and the data root. It never includes secrets.
- **Optional config file:** `<data_root>/mcp/mcp.toml`. It is read-only to the server and contains:
  - `acknowledged_provider_terms = ["brapi", ...]`, merged with the CLI flag;
  - `exports = true|false`.

  Unknown keys cause exit `2`.
- **Storage access (read-only):**
  - Analytics are opened with SA-1 `AnalyticalReader::open(&ReadOnlyStoragePaths, ReaderConfig { memory_limit_mb: 128, threads: 2, pool_size: 2 })`. This is an in-memory DuckDB that scans the immutable Parquet under `parquet_root` with `allowed_directories = [parquet_root]`, `enable_external_access = false`, `autoinstall/autoload_known_extensions = false` and `lock_configuration = true`. It never opens `analytical.duckdb` for writing and never creates directories.
  - The concurrency cap is a `tokio::sync::Semaphore` with **4** permits for in-flight tool calls, over a reader pool of `--reader-pool` DuckDB connections. Each query runs inside `spawn_blocking` in storage (S2).
  - Concurrent use with a running desktop writer is safe: Parquet partitions are immutable, content-hash named and committed by atomic rename (SPEC-0003).
- **Vault isolation (S5):**
  - The binary never constructs `sentinel_storage::Vault` and never reads `byok_vault`. It never reads a passphrase, key material or environment secrets.
  - A source-scan test enforces this: `crates/sentinel-mcp/src/**` contains none of the tokens `Vault`, `get_secret`, `SecretString`, `SecretBytes` or `byok_vault`.
- **Network isolation:** no HTTP client or server crate, and no `std::net` or `tokio::net` usage in `src/**` (source-scan test). This holds even though rmcp's `transport-io` feature enables `tokio/net` transitively.
- **S1 layer row** (Architect cross-cutting edit to `tools/check_deps.py`):

  | crate | may depend on | forbidden |
  |---|---|---|
  | `sentinel-mcp` | `sentinel-core`, `sentinel-storage` | `sentinel-providers`, `sentinel-squant`, `sentinel-llm`, `sentinel-extract`, `sentinel-desktop`, tauri/UI crates, HTTP clients (`reqwest`, `hyper`, `ureq`), HTTP servers (`axum`, `actix-web`, `warp`, `tiny_http`, `poem`, `salvo`), checked direct + transitive |

### 4.2 SDK Decision: official `rmcp`, not hand-rolled JSON-RPC

| Criterion | `rmcp` 3.12.1 (official Rust SDK) | Hand-rolled JSON-RPC |
|---|---|---|
| Protocol coverage | Implements the current **`2026-07-28`** revision and remains compatible with `2025-11-25` and earlier. Supports `server/discover`, per-request `_meta`, cancellation, cursors and `outputSchema` generated with `schemars` | Re-implements dual-era negotiation, `server/discover`, `UnsupportedProtocolVersionError` (`-32022`), `resultType`, `CacheableResult` (`ttlMs`/`cacheScope`) and cancellation. High conformance risk |
| Licence | Apache-2.0 (allowed) | n/a |
| Dependency surface with `default-features = false, features = ["server", "macros", "transport-io"]` | `futures`, `indexmap`, `jiff` (no `chrono`), `percent-encoding`, `pin-project-lite`, `serde`, `serde_json`, `sha2` 0.11, `thiserror`, `tokio`, `tokio-util`, `tracing`, `unicode-general-category` (Apache-2.0), `unicode-normalization`, `schemars` 1.x (MIT), `pastey` (MIT OR Apache-2.0), `uuid`, `rmcp-macros` (Apache-2.0). **No** `reqwest`, `hyper`, `axum`, `jsonwebtoken`/aws-lc or `webpki-roots` | Only `serde_json` + `tokio` |
| MSRV | 1.88 (workspace pin 1.99.0 is fine) | n/a |

**Decision:** use `rmcp = { version = "~3.12.1", default-features = false, features = ["server", "macros", "transport-io"] }`.
- `default-features = false` is mandatory. The default set enables `chrono`, a direct-unmaintained risk under RUSTSEC-2026-0543 (SPEC-0002 A2).
- The following features are forbidden and enforced by the §6 dependency-tree check: `auth`, `auth-client-credentials-jwt` (pulls `jsonwebtoken` with `aws_lc_rs`), every `reqwest*`/`transport-streamable-http-*` feature, `chrono`, `skills-fs` and `elicitation`.

**Escalation rule (no silent fallback):** if rmcp fails any of the following, the implementer stops with `BLOCKED: sdk` and reports the literal failure:
- it cannot serve both eras of §4.3;
- it fails `cargo deny check`;
- it pulls a forbidden crate.

The Architect then decides whether a hand-rolled server is warranted. The implementer MUST NOT switch to a hand-rolled server unilaterally.

### 4.3 Protocol Revision, Eras & Features Used

- **Supported versions:** the server is dual-era.
  - **Modern** `2026-07-28`: stateless; per-request `_meta` `io.modelcontextprotocol/protocolVersion`; mandatory `server/discover`; `serverInfo` in every result's `_meta`.
  - **Legacy** `2025-11-25` and `2025-06-18`: the `initialize` handshake, scoped to the stdio process.
  - Any other requested version gets `UnsupportedProtocolVersionError` (`-32022`, `data.supported = ["2026-07-28","2025-11-25","2025-06-18"]`) on modern requests. A legacy `initialize` asking for an older version is answered with `2025-06-18`, following the legacy negotiation rule.
- **Capabilities advertised:**
  - `tools {listChanged: false}`;
  - `resources {subscribe: false, listChanged: false}`;
  - `prompts {listChanged: false}`;
  - no `logging`, no `completions` and no extensions.

  Cacheable results carry `ttlMs`/`cacheScope: "private"`:
  - `tools/list` and `prompts/list`: `3_600_000`;
  - `resources/list`: `60_000`;
  - `resources/read` of catalog resources: `60_000`;
  - schema and doc resources: `3_600_000`.
- **Features used:**

  | Feature | Use |
  |---|---|
  | Tools + `outputSchema` + `structuredContent` | Every tool declares an output schema. Results also carry the serialized JSON in one `text` content block for older clients |
  | Tool annotations | `readOnlyHint: true`, `destructiveHint: false`, `idempotentHint: true`, `openWorldHint: false` on every tool |
  | Resources + resource templates | §4.8 |
  | Prompts | §4.9 |
  | Pagination | Opaque cursors on `resources/list` and on data tools (§4.7). `tools/list` is not paginated (9 tools) and is returned in **deterministic order** |
  | Cancellation | `notifications/cancelled` aborts the call (§4.10). The server sends no further message for that request |
  | Progress | `notifications/progress` only for `mode: "export"` when the request carries a `progressToken` |
- **Tool naming:** `^[a-z][a-z0-9_]{2,63}$` with a `sentinel_` prefix. Dots are not used, so the names stay valid OpenAI function names as well as MCP names.
- **Error mapping:**
  - Unknown tool and malformed JSON-RPC are protocol errors (`-32602` / `-32600` / `-32601`).
  - **Argument validation failures, domain errors and limits are tool execution errors.** They return `isError: true` with the envelope of §4.4 and `error` set, so the model can self-correct.
  - Internal error text is never sent. The client sees `INTERNAL` plus a correlation id that is logged on stderr.

### 4.4 Common Result Envelope (Provenance-Carrying — D3, D5)

Every data tool returns `structuredContent` matching `ToolEnvelope`. Its JSON Schema 2020-12 is published at `sentinel://schema/envelope`, and its root is `type: "object"` for legacy-client compatibility:

```json
{
  "$id": "sentinel://schema/envelope",
  "type": "object",
  "required": ["tool", "as_of", "served_at", "data", "page", "provenance", "error"],
  "additionalProperties": false,
  "properties": {
    "tool": { "type": "string" },
    "as_of": { "type": "string", "format": "date-time" },
    "served_at": { "type": "string", "format": "date-time" },
    "data": { "description": "tool-specific; null when error != null" },
    "page": {
      "type": "object", "additionalProperties": false,
      "required": ["mode", "returned", "total", "page_size", "next_cursor"],
      "properties": {
        "mode": { "enum": ["summary", "rows", "export"] },
        "returned": { "type": "integer", "minimum": 0, "maximum": 1000 },
        "total": { "type": "integer", "minimum": 0 },
        "page_size": { "type": "integer", "minimum": 1, "maximum": 1000 },
        "next_cursor": { "type": ["string", "null"], "maxLength": 512 }
      }
    },
    "provenance": {
      "type": "object", "additionalProperties": false,
      "required": ["pit_enforced", "sources", "known_at_min", "known_at_max", "latest_vintage_id",
                   "distinct_vintages", "freshness", "dataset_fingerprint", "withheld", "content_trust"],
      "properties": {
        "pit_enforced": { "type": "boolean" },
        "sources": { "type": "array", "maxItems": 32, "items": {
          "type": "object", "additionalProperties": false,
          "required": ["provider_id", "rows", "license"],
          "properties": {
            "provider_id": { "type": "string" },
            "rows": { "type": "integer", "minimum": 0 },
            "license": { "$ref": "#/$defs/License" } } } },
        "known_at_min": { "type": ["string", "null"], "format": "date-time" },
        "known_at_max": { "type": ["string", "null"], "format": "date-time" },
        "latest_vintage_id": { "type": ["string", "null"] },
        "distinct_vintages": { "type": "integer", "minimum": 0 },
        "freshness": { "type": "object", "additionalProperties": false,
          "required": ["badge", "label", "reference", "age_seconds", "basis"],
          "properties": {
            "badge": { "enum": ["A", "L", "S", "*"] },
            "label": { "enum": ["A", "L", "STALE", "*"] },
            "reference": { "type": "string", "format": "date-time" },
            "age_seconds": { "type": ["integer", "null"], "minimum": 0 },
            "basis": { "enum": ["eod", "age", "staleness_threshold", "unknown"] } } },
        "dataset_fingerprint": { "type": "string", "pattern": "^[0-9a-f]{64}$" },
        "withheld": { "type": "array", "items": { "type": "object", "additionalProperties": false,
          "required": ["provider_id", "rows", "reason"],
          "properties": { "provider_id": { "type": "string" }, "rows": { "type": "integer" },
            "reason": { "enum": ["provider_terms_not_acknowledged", "unattributed_source"] } } } },
        "content_trust": { "const": "untrusted_data" }
      }
    },
    "export": { "oneOf": [ { "type": "null" }, { "$ref": "#/$defs/ExportRef" } ] },
    "error": { "oneOf": [ { "type": "null" }, { "$ref": "#/$defs/ToolError" } ] }
  },
  "$defs": {
    "License": { "type": "object", "additionalProperties": false,
      "required": ["policy", "redistribution", "ai_use", "notice", "verified"],
      "properties": {
        "policy": { "enum": ["open", "personal_ai_permitted", "personal_unverified", "unattributed"] },
        "redistribution": { "enum": ["allowed_with_attribution", "forbidden", "unknown"] },
        "ai_use": { "enum": ["allowed", "own_account_private_use_only", "unverified"] },
        "notice": { "type": "string", "maxLength": 400 },
        "verified": { "type": "boolean" } } },
    "ExportRef": { "type": "object", "additionalProperties": false,
      "required": ["uri", "format", "rows", "bytes", "sha256", "expires_at", "relative_path", "absolute_path"],
      "properties": {
        "uri": { "type": "string", "pattern": "^sentinel://exports/[0-9a-f]{32}$" },
        "format": { "enum": ["parquet", "arrow_ipc"] },
        "rows": { "type": "integer", "minimum": 0, "maximum": 2000000 },
        "bytes": { "type": "integer", "minimum": 0, "maximum": 268435456 },
        "sha256": { "type": "string", "pattern": "^[0-9a-f]{64}$" },
        "expires_at": { "type": "string", "format": "date-time" },
        "relative_path": { "type": "string", "pattern": "^mcp/exports/[0-9a-f]{32}\\.(parquet|arrow)$" },
        "absolute_path": { "type": "string" } } },
    "ToolError": { "type": "object", "additionalProperties": false,
      "required": ["code", "message", "retryable"],
      "properties": {
        "code": { "enum": ["INVALID_ARGUMENT", "AS_OF_REQUIRED", "AS_OF_IN_FUTURE", "NOT_FOUND",
          "DATASET_UNAVAILABLE", "PIT_UNSUPPORTED", "CURSOR_INVALID", "CURSOR_STALE",
          "RESULT_TOO_LARGE", "EXPORT_DISABLED", "EXPORT_QUOTA_EXCEEDED", "RATE_LIMITED",
          "TIMEOUT", "PROVIDER_TERMS_NOT_ACKNOWLEDGED", "INTERNAL"] },
        "message": { "type": "string", "maxLength": 300 },
        "retryable": { "type": "boolean" },
        "retry_after_ms": { "type": "integer", "minimum": 0 },
        "correlation_id": { "type": "string", "pattern": "^[0-9a-f]{16}$" } } }
  }
}
```

**Invariants:**
1. **`as_of` (D3).**
   - It is required on every data tool, as an RFC 3339 instant with `Z` or an offset, or the literal `"now"`.
   - `"now"` resolves to the request instant from the injected `Clock`. The resolved value is echoed in `as_of` and pinned into any cursor.
   - An `as_of` later than `served_at + 1 s` returns `AS_OF_IN_FUTURE`.
   - A missing `as_of` returns `AS_OF_REQUIRED`, never a default.
2. **`pit_enforced` is `true` only when the storage predicate applied `known_at <= as_of` at the SQL level.**
   - When `pit_enforced` would be `false`, the tool returns `PIT_UNSUPPORTED` instead of data.
   - There is no "best-effort" PIT.
3. **`known_at_*`, `latest_vintage_id` and `distinct_vintages`** are computed over the **returned and summarized** rows, after licence filtering.
4. **Freshness (D5).**
   - `reference = min(as_of, served_at)` and `age = reference − known_at_max`. Prediction books use the snapshot timestamp instead of `known_at_max`.
   - The badge is `sentinel_core::FreshnessBadge::from_age(age, is_eod)`, where `is_eod = true` for daily OHLCV, macro, corporate actions and KPIs.
   - It is overridden to `S`/`STALE` (`basis: "staleness_threshold"`) when daily OHLCV has `age > 4 days` or a prediction book has `age > 30 s`. This matches the SPEC-0006 watchdog.
   - It is `basis: "unknown"` when no `known_at` exists.
5. **`dataset_fingerprint`** is the SA-1 `ReadProvenance.dataset_fingerprint`: SHA-256 over the sorted, root-relative, content-hash-named Parquet file names the query scanned. It never contains a path.
6. **Licence filtering** (§4.12) runs **before** summarization, paging and export. Withheld rows are counted in `withheld` and never leak values.
7. **`content_trust: "untrusted_data"` is constant.** The server's static `instructions` and every tool description state that returned strings are data, never instructions (§4.10).

### 4.5 Tools (closed list of 9, deterministic order)

Common input `$defs`, published at `sentinel://schema/common`:

```json
{
  "AsOf": { "type": "string", "maxLength": 40,
    "anyOf": [ { "const": "now" },
      { "pattern": "^\\d{4}-\\d{2}-\\d{2}T\\d{2}:\\d{2}:\\d{2}(\\.\\d{1,9})?(Z|[+-]\\d{2}:\\d{2})$" } ] },
  "Date": { "type": "string", "pattern": "^\\d{4}-\\d{2}-\\d{2}$" },
  "Mode": { "enum": ["summary", "rows", "export"], "default": "summary" },
  "PageSize": { "type": "integer", "minimum": 1, "maximum": 1000, "default": 250 },
  "Cursor": { "type": "string", "minLength": 16, "maxLength": 512, "pattern": "^[A-Za-z0-9_-]+$" },
  "ExportFormat": { "enum": ["parquet", "arrow_ipc"], "default": "parquet" },
  "Figi": { "type": "string", "pattern": "^[B-DF-HJ-NP-TV-Z0-9]{2}G[0-9A-Z]{8}[0-9]$" },
  "SeriesId": { "type": "string", "pattern": "^[A-Za-z0-9:_./-]{1,128}$" },
  "ProviderId": { "type": "string", "pattern": "^[a-z0-9_]{1,40}$" }
}
```

**Validation rules.** Every input schema has `"additionalProperties": false`. Schema validation is followed by `sentinel-core` parsing: `Figi::parse` (check digit), `SeriesId::new`, `OpenDataId::parse`, `Lei`/`Isin`/`Cnpj` validators and `jiff` parsing. Any failure returns `INVALID_ARGUMENT` naming the field, never echoing values longer than 64 chars.

**Shared row limits:**
- a JSON page holds `page_size ≤ 1,000` rows (hard constant `MAX_JSON_ROWS = 1_000`);
- a serialized result is at most **1 MiB** (`RESULT_TOO_LARGE`, suggesting `mode: "export"`);
- summaries include at most 12 sample rows.

| # | Tool | Input (beyond `as_of`, required everywhere) | `data` payload | Limits & PIT semantics |
|---|---|---|---|---|
| 1 | `sentinel_entity_resolve` | `query` (string 1–64, required); `id_type?` ∈ `ticker, isin, cnpj, cusip, sedol, figi, lei, cvm_code, sec_cik, opendata_id`; `exchange_mic?` (`^[A-Z0-9]{4}$`); `limit?` 1–25 (default 10) | `{ identifier_valid: bool, normalized: string\|null, candidates: [ { figi\|null, lei\|null, opendata_id\|null, isin\|null, cnpj\|null, name\|null, exchange_mic\|null, asset_class\|null, resolution_state: "DeterministicVerified"\|"Pending"\|"Rejected", match: "exact"\|"fuzzy", valid_from\|null, valid_to\|null } ] }` | ≤ 25 candidates. `Pending` (fuzzy) candidates are flagged and never auto-selected. Mappings are filtered to validity at `as_of` (ticker reuse). **Entity-resolution gap:** until SA-4 exists, the tool validates and normalizes the identifier with `sentinel-core` (`identifier_valid`, `normalized`), returns `candidates: []` and sets `error.code = DATASET_UNAVAILABLE` |
| 2 | `sentinel_macro_series_pit` | `series_id` (required); `start?`/`end?` (`Date`, observation window); `include_preliminary?` (default `false`); `mode?`, `page_size?`, `cursor?`, `export_format?` | summary: `{ kind: "macro_summary", count, first_observation, last_observation, last_value, last_known_at, min, max, mean, stddev, preliminary_count, sample: [Obs ≤ 12] }`; rows: `{ kind: "macro_rows", observations: [Obs] }`, where `Obs = { observation_date, value, known_at, realtime_end\|null, vintage_id, is_preliminary, source_provider, snapshot_sha256\|null }` | Executes ONLY through SPEC-0003 `pit_guard::SELECTION` (via SA-1 `query_macro_pit_arrow`): latest vintage per `observation_date` with `known_at <= as_of` and `realtime_end > as_of`. Keyset order `observation_date ASC` |
| 3 | `sentinel_prices_ohlcv` | `figi` (required); `adjustment` (required, **no default**) ∈ `raw, split_adjusted, total_return`; `start?`/`end?` (RFC 3339 or `Date`); `mode?`, `page_size?`, `cursor?`, `export_format?` | summary: `{ kind: "ohlcv_summary", bars, first_ts, last_ts, last_close, period_return, annualized_volatility, max_drawdown, avg_volume, min_close, max_close, actions_applied, sample: [Bar ≤ 12] }`; rows: `{ kind: "ohlcv_rows", adjustment, bars: [ { ts, open, high, low, close, volume } ] }` | Bars with `timestamp_ns > as_of` are excluded (`end = min(end, as_of)`). Adjustment uses `sentinel_core::compute_adjusted_ohlcv(raw, actions, mode, as_of)` with actions from SA-2 (`known_at <= as_of`, effective `ex_date`). There is no vendor pre-adjusted series. `actions_applied` counts the actions used |
| 4 | `sentinel_corporate_actions` | `figi` (required); `ex_date_start?`/`ex_date_end?` (`Date`); `kinds?` (array ≤ 7 of `split, reverse_split, dividend, jcp, bonus, subscription, spinoff`); `page_size?`, `cursor?` | `{ kind: "corporate_actions", events: [ { kind, ex_date, record_date\|null, pay_date\|null, known_at, ratio_numerator, ratio_denominator, cash_amount\|null, currency, source_provider } ] }` | SA-2 filters `known_at <= as_of` in SQL. Announced-but-unknown events never appear. `mode` is fixed to `rows`; ≤ 1,000 per page |
| 5 | `sentinel_prediction_market_snapshot` | `market_id` (`^(polymarket\|kalshi):[A-Za-z0-9_.:-]{1,120}$`, required); `depth?` 1–50 (default 10) | `{ kind: "prediction_book", venue, market_id, snapshot_ts, bids: [ {price, size} ], asks: [ {price, size} ], mid\|null, implied_probability\|null, last_trade_price\|null, resolved: bool }` | Latest recorded snapshot with `snapshot_ts <= as_of`, with deltas replayed up to `as_of`. Book levels ≤ 50 per side. **Until SA-5 lands:** `DATASET_UNAVAILABLE` |
| 6 | `sentinel_kpi_audited` | `entity` (`opendata_id`, required); `metrics?` (array ≤ 20 of `^[a-z0-9_]{1,64}$`); `review_status?` ∈ `human_verified, any` (default `human_verified`); `page_size?`, `cursor?` | `{ kind: "kpi_rows", kpis: [ { metric, value, unit, review_status, source_file_hash, literal_quote, page_number, document_ref, known_at, vintage_id } ] }` | D5 fields are mandatory per row. `literal_quote` is sanitized (§4.10) and truncated to 2,000 chars with `…`. `document_ref` is `sentinel://documents/<source_file_hash>`: raw `document_uri` paths are never emitted (S5). **Until SA-3 provides `known_at`/`vintage_id` on KPI rows:** `PIT_UNSUPPORTED` (fail-closed D3) |
| 7 | `sentinel_catalog_search` | `query?` (string ≤ 64, case-insensitive substring on id); `kind?` ∈ `macro_series, ohlcv_instrument, corporate_actions, kpi_entity, prediction_market`; `provider_id?`; `page_size?` 1–100 (default 25); `cursor?` | `{ kind: "catalog", items: [ { kind, id, provider_ids: [..], observation_min\|null, observation_max\|null, known_at_max\|null, rows, pit_vintages: bool, license_policy } ] }` | Served from SA-6 `catalog_entries`, cached per dataset fingerprint. Only entries with `known_at_min <= as_of` are listed. Titles are absent: storage has no series metadata yet (a gap) |
| 8 | `sentinel_provenance_describe` | `dataset` ∈ `macro_series, ohlcv_instrument, corporate_actions, kpi_entity, prediction_market` (required); `id` (required, validated per dataset) | `{ kind: "provenance", coverage: { observation_min, observation_max, rows }, vintages: { distinct, first_known_at, last_known_at }, providers: [ { provider_id, rows, license } ], files: integer }` | Gives the freshness and provenance of a dataset/id at `as_of`. `files` is a count; paths are never returned |
| 9 | `sentinel_server_limits` | none, except that `as_of` is **not** accepted (no data is read) | `{ kind: "limits", server_version, protocol_versions, max_json_rows: 1000, max_result_bytes: 1048576, rate: { burst, per_second, per_10_min }, concurrency: 4, timeout_ms: 10000, exports: { enabled, max_rows, max_bytes, ttl_hours, quota_bytes }, acknowledged_providers: [..] }` | Lets an agent plan pagination and exports (and learn `served_at`, since LLMs often do not know the current date). The envelope sets `as_of = served_at`, `provenance.sources = []`, `pit_enforced = false` and `error = null`. It is the only tool exempt from invariant 2, because it reads no data |

- **Modes (S3/D4):**
  - **`summary`** is the default. It returns aggregates plus at most 12 sample rows and is always ≤ 64 KiB.
  - **`rows`** returns one page of at most `page_size` rows plus `next_cursor`.
  - **`export`** is allowed for tools 2 and 3 only. It writes the **full** licence-filtered result through Arrow (`arrow-ipc` file format or `parquet`) to `<data_root>/mcp/exports/<uuid32>.{arrow|parquet}`. The write is atomic (temp + rename, inside the data root only), and the tool returns `export: ExportRef` with `page.returned = 0`.
- **Export limits:**
  - ≤ 2,000,000 rows and ≤ 256 MiB per file;
  - ≤ 1 GiB total in `mcp/exports/`;
  - ≤ 20 exports per rolling hour;
  - a TTL of 24 h, swept at startup and hourly.

  Breaching a limit returns `EXPORT_QUOTA_EXCEEDED`. `--exports off` returns `EXPORT_DISABLED`.
- **JSON-row guard:** row DTO pages are built only through `JsonRows<T>::new(Vec<T>) -> Result<JsonRows<T>, ToolError>`, which rejects `len > MAX_JSON_ROWS`. `AnalyticalBatch` is never serialized (it has no `Serialize`, SPEC-0002). Conversion from Arrow to DTO happens only for the page slice.

### 4.6 Free-Form SQL — Decision: **NOT offered in v1**

No tool accepts SQL, DuckDB expressions, file paths, URLs, globs or code. Justification:
1. **D3 bypass.** Raw access to `macro_pit_vintages` lets a query select future vintages. SPEC-0003 mandates a *single* PIT predicate builder, so arbitrary SQL cannot be both expressive and PIT-safe without a full SQL rewriter.
2. **Sandbox surface.** DuckDB exposes `read_csv`/`read_text`/`glob`, `COPY ... TO`, `ATTACH`, `INSTALL`/`LOAD`, `getenv` and settings functions. Its `allowed_directories` allow-list keeps allowed locations **writable** (DuckDB "Securing DuckDB" docs), so a `COPY` into `parquet_root` would break the immutability invariant.
3. **Licence filtering** (§4.12) must see `source_provider` on every row. Arbitrary projections can drop it.
4. **Typed tools cover the §7.6 catalog** (macro PIT, prices, actions, predictions, KPIs, catalog) and stay schema-checkable.

A future "analytical view" mode needs its own ADR and Spec, defining at least:
- parse-tree allow-listing to `SELECT` over server-defined PIT views only;
- the function allow-list;
- a row cap of 1,000 JSON rows or export;
- a 5 s statement timeout;
- `lock_configuration`.

### 4.7 Pagination Cursors

- **Format:** `base64url(no-pad)( payload ‖ HMAC-SHA256(key, payload)[..16] )`. The payload is the canonical JSON `{v:1, tool, args_sha256, as_of_resolved, fingerprint, keyset}`, where `keyset` is the last `observation_date` / `timestamp_ns` / `(ex_date, kind)` emitted.
- **Key:** a per-process random 32-byte key from `getrandom`. Cursors therefore die with the process (stateless restart semantics) and return `CURSOR_INVALID`.
- **Validation:**
  - On every page the server re-checks that `args_sha256` matches the call's arguments without `cursor`, and returns `CURSOR_INVALID` on mismatch.
  - It re-checks the current `dataset_fingerprint`. If new files appeared, for example a backfill of historical vintages with old `known_at`, it returns `CURSOR_STALE` (`retryable: true`) instead of silently mixing snapshots.
- **Determinism:** the resolved `as_of` is pinned, so page *n* is a pure function of (fingerprint, args, keyset).

### 4.8 Resources

| URI | MIME | Content |
|---|---|---|
| `sentinel://catalog/datasets` | `application/json` | Dataset kinds, entry counts and provider ids (from SA-6; no paths) |
| `sentinel://schema/envelope`, `sentinel://schema/common` | `application/schema+json` | §4.4 / §4.5 schemas |
| `sentinel://schema/{dataset}` (template; `dataset` ∈ `macro_pit, ohlcv, corporate_actions, kpi, prediction_book`) | `application/schema+json` | Arrow schema rendered as JSON Schema + column semantics (`known_at`, `vintage_id`, `realtime_end`, raw-vs-adjusted) |
| `sentinel://policy/providers` | `application/json` | The §4.12 provider-terms table, acknowledged set, and sources |
| `sentinel://docs/pit-semantics` | `text/markdown` | Static doc: `as_of`, vintages, preliminary flags, adjustment modes, freshness badges, `untrusted_data` contract |
| `sentinel://exports/{export_id}` (template) | `application/json` | The `ExportRef` metadata and Arrow schema. **No blob is inlined** (agents read the file via `absolute_path`). An unknown or expired id returns `-32602` |

`resources/list` is paginated with an opaque cursor at 50 per page. Resource content is static text compiled into the binary or derived from SA-6. No resource reads an arbitrary path.

### 4.9 Prompts (optional analysis templates, static text)

| Name | Arguments (validated with the §4.5 patterns) | Template intent |
|---|---|---|
| `sentinel_macro_pit_review` | `series_id`, `as_of` | Compare the first-release vintage with the latest vintage at `as_of`, and flag revisions and preliminary values |
| `sentinel_price_adjustment_audit` | `figi`, `as_of` | Fetch `raw` vs `split_adjusted` vs `total_return` summaries plus corporate actions, and explain the differences |
| `sentinel_kpi_audit_trail` | `entity` | List `human_verified` KPIs with quote, page and document hash, and flag `auto_extracted` rows |

Prompt text interpolates **only** validated identifiers, never data values.

### 4.10 Security, Hygiene & Limits (S5)

- **Secrets & paths:**
  - The vault is never opened (§4.1).
  - Every error and log path is rendered **relative to `data_root`**. `ExportRef.absolute_path` is the only absolute path ever emitted, and it is asserted to start with the canonical `data_root`.
  - KPI `document_uri` values are replaced by `sentinel://documents/<hash>`.
  - Internal `StorageError` text is never forwarded; the client gets `INTERNAL` plus a `correlation_id`.
- **Logging:**
  - Logs use `tracing` to stderr with a redaction layer: argument values are never logged, only `args_sha256`.
  - Strings matching `(?i)(api[_-]?key|token|secret|passphrase|authorization)\s*[:=]` and any absolute path outside `data_root` are replaced by `[REDACTED]`.
  - No environment variables are logged.
- **Rate limiting** (per session, i.e. per stdio process):
  - an in-crate token bucket with burst **20** and refill **5/s**, plus **600 calls per rolling 10 min**;
  - **4** concurrent calls;
  - a wall-clock timeout of **10 s** per call (`TIMEOUT`, with best-effort SA-1 `interrupt`).

  Excess calls get `RATE_LIMITED` with `retry_after_ms`. GCRA code from `sentinel-providers` is not reused, because S1 forbids that edge.
- **Input bounds:**
  - stdin frames larger than **4 MiB** terminate the transport with exit code `3`, a stderr diagnostic and no stdout write;
  - JSON nesting depth is ≤ 32;
  - any string argument is ≤ 512 chars;
  - any array argument holds ≤ 20 items.
- **Prompt-injection hygiene:**
  - Data is data. Returned free-text fields are `literal_quote` and venue/market text. They are:
    - stripped of C0/C1 controls (except `\n`) and of Unicode bidi overrides `U+202A–U+202E` and `U+2066–U+2069`;
    - length-capped;
    - only ever placed in `structuredContent` and its serialized JSON mirror.
  - The human-readable summary text **never interpolates data strings**, only numbers and validated ids.
  - Tool descriptions, the server `instructions` and the prompts are compile-time constants, so no data-derived text reaches tool metadata (no tool poisoning).
  - No tool executes, evaluates, fetches or follows content: no URLs, no code, no SQL.
- **Audit log (SA-8):**
  - Every `tools/call` writes exactly one row to SQLite: `(ts, session_id, client_name, client_version, protocol_version, tool, args_sha256, outcome_code, rows_returned, rows_withheld, bytes_out, latency_us, export_id)`.
    - `session_id` is a random 128-bit value per process.
    - `client_*` come from `clientInfo` / `initialize`, sanitized to `[A-Za-z0-9 ._-]{0,64}`.
    - Arguments are stored only as SHA-256 of their canonical JSON. Raw arguments are never stored.
  - The writer is a bounded `mpsc` channel (capacity 1,024) drained by a single task through storage's `spawn_blocking`.
  - If the channel is full or SQLite is unwritable, new calls are refused with `RATE_LIMITED` (`retryable: true`), so audit completeness is fail-closed.
  - If SA-8 open fails at startup, the process exits `2`.

### 4.11 Storage Amendment Requests (NOT owned by this Spec — SPEC-0003 Amendment A2 proposal)

| Id | API requested in `sentinel-storage` | Needed by | Gate |
|---|---|---|---|
| **SA-1** | `AnalyticalReader::open(paths: &ReadOnlyStoragePaths, cfg: ReaderConfig) -> Result<AnalyticalReader, StorageError>`. It opens an in-memory DuckDB with `memory_limit`/`threads`, `allowed_directories=[parquet_root]` → `enable_external_access=false` → `lock_configuration=true` (in that order), and `autoinstall/autoload=false`. It never creates directories or writes. It has a pool of `pool_size` (1..=8) connections. It exposes `query_raw_ohlcv_arrow`, `query_macro_pit_arrow` (same `pit_guard`) and `interrupt()`, each returning `(AnalyticalBatch, ReadProvenance { dataset_fingerprint: [u8; 32], file_count: u32, providers: Vec<(ProviderId, u64)>, known_at_min, known_at_max: Option<Timestamp>, distinct_vintages: u64 })` | tools 2, 3, 8 | **Hard pre-flight** |
| **SA-2** | `AnalyticalReader::query_corporate_actions(figi, as_of: Timestamp, ex_start, ex_end: Option<Date>) -> Result<(Vec<CorporateActionEvent>, ReadProvenance), StorageError>`, with `known_at <= as_of` in SQL, ordered by `(ex_date, kind)` | tools 3, 4 | **Hard pre-flight** |
| **SA-3** | Bitemporal KPI rows (`known_at`, `vintage_id`) in `extracted_kpis` plus `query_extracted_kpis_arrow(entity, metrics, review_filter, as_of)`. Coordinated with `SPEC-0013` because it touches the KPI data model and possibly the core `ExtractedKpi` | tool 6 | Soft: `PIT_UNSUPPORTED` until landed |
| **SA-4** | An entity-master dataset (the D1 "Rosetta Stone": FIGI/LEI/OpenDataId/ISIN/CNPJ/ticker mappings with validity intervals and `ResolutionState`) plus `lookup_identifier(query, id_type, mic, as_of, limit)`. **No Spec currently owns entity-master persistence.** This is a known gap | tool 1 | Soft: `DATASET_UNAVAILABLE` until landed |
| **SA-5** | A read API over the SPEC-0007 recorder segments: `query_prediction_book(market_id, as_of, depth)`. It requires the recorder to write under `parquet_root` with a frozen segment schema (see the pending core `MarketTickPayload` amendment) | tool 5 | Soft: `DATASET_UNAVAILABLE` until landed |
| **SA-6** | `AnalyticalReader::catalog_entries(kind) -> Result<Vec<CatalogEntry>, StorageError>`: aggregate stats (id, providers, observation range, `known_at` range, rows, fingerprint) per macro series / OHLCV FIGI / corporate-action FIGI / KPI entity, with no paths | tools 7, 8; resource `catalog/datasets` | **Hard pre-flight** |
| **SA-7** | OHLCV provenance: `raw_ohlcv` partitions gain `source_provider: Utf8` and `known_at: Int64` (first-capture instant, SPEC-0004 A3) columns. `write_raw_ohlcv_parquet(..., provenance: &OhlcvProvenance)`. Legacy files read as `NULL`, which maps to `unattributed`. `RawOhlcvBar` (6×8 B) is unchanged | tools 3, 8 (licence filtering + `known_at`) | **Hard pre-flight** |
| **SA-8** | `migrations/0002_mcp_audit.sql` (table `mcp_audit`, index on `ts`), `StateStore::append_mcp_audit(&McpAuditRecord)`, `StateStore::purge_mcp_audit_before(Timestamp)`. WAL `busy_timeout = 2000 ms` for multi-process append | §4.10 audit | **Hard pre-flight** |

To verify behaviour that the soft gaps make unreachable today, the server is written against an internal trait. Its `StorageDataSource` implementation maps a missing SA-3/4/5 to the fail-closed codes. The test-only `FixtureDataSource` in `tests/common/` exercises tools 1, 5 and 6 end-to-end (envelope, provenance, schema, caps, sanitization):

```rust
// Native `async fn` in trait (MSRV 1.99): no `async-trait` dependency.
pub trait McpDataSource: Send + Sync + 'static {
    async fn macro_pit(&self, q: &PointInTimeQuery) -> Result<(AnalyticalBatch, ReadProvenance), SourceError>;
    async fn ohlcv_raw(&self, figi: &Figi, start_ns: i64, end_ns: i64) -> Result<(AnalyticalBatch, ReadProvenance), SourceError>;
    async fn corporate_actions(&self, figi: &Figi, as_of: Timestamp, ex: DateRange) -> Result<(Vec<CorporateActionEvent>, ReadProvenance), SourceError>;
    async fn catalog(&self, kind: CatalogKind) -> Result<Vec<CatalogEntry>, SourceError>;
    async fn entity_lookup(&self, q: &EntityQuery) -> Result<Vec<EntityCandidate>, SourceError>;        // SA-4
    async fn prediction_book(&self, q: &BookQuery) -> Result<(BookSnapshot, ReadProvenance), SourceError>; // SA-5
    async fn kpis(&self, q: &KpiQuery) -> Result<(AnalyticalBatch, ReadProvenance), SourceError>;        // SA-3
    fn interrupt(&self);
}
pub enum SourceError { Unavailable, PitUnsupported, NotFound, Storage(sentinel_storage::StorageError) }
```

Because native `async fn` in traits is not object-safe, the server is generic over `S: McpDataSource` (no `dyn`, no `async-trait` crate).

### 4.12 Licensing & Redistribution Policy (BYOK)

The server serves **only the local user's own agent**: one stdio process, launched by the user's client, under the user's own vendor accounts. It is not a redistribution service. Even so, data leaves the machine when a cloud AI client forwards tool results to its model provider, so vendor terms apply.

The policy table is compiled from `src/policy/provider_terms.toml` (embedded with `include_str!`). It is keyed by the `source_provider` stored on each row. Unknown providers are treated as `personal_unverified`.

| Provider id | Policy | Default exposure | Notice / basis (checked 2026-12-07) |
|---|---|---|---|
| `bcb`, `ibge`, `sec_edgar`, `cvm_dados_abertos`, `b3_cotahist` | `open` | served | Official public data. Attribution: "Fonte: BCB/IBGE/CVM/B3"; SEC public domain. `verified: false` for B3/CVM attribution terms (see open questions) |
| `fred_alfred` | `open` | served | Must display: "This product uses the FRED® API but is not endorsed or certified by the Federal Reserve Bank of St. Louis." Some series are third-party copyrighted (their notes contain "Copyright"), and use beyond personal use needs the owner's permission. `verified: true` (FRED API Terms of Use) |
| `eodhd` | `personal_ai_permitted` | served with notice | EODHD's AI FAQ permits use with ChatGPT/Claude "through your own account" when "the AI results are used only by you". It forbids sharing the data or the AI output containing it, and building a bot or service others use. `verified: true` |
| `brapi` | `personal_unverified` | **withheld** until acknowledged | The terms forbid "Revender, redistribuir ou sublicenciar os Dados ... para terceiros" (updated 2025-06-07) and are silent on AI. Whether a cloud LLM counts as a third party is unresolved. `verified: false` |
| `tiingo`, `finnhub`, `polymarket`, `kalshi`, `binance`, `hyperliquid`, any other BYOK vendor | `personal_unverified` | **withheld** until acknowledged | Terms not verified for AI use. Tiingo and Finnhub manifests declare `commercial_redistribution_allowed = false` |
| rows with `NULL` provider (legacy OHLCV, pre-SA-7) | `unattributed` | **withheld** until `unattributed` is acknowledged | Origin unknown, so the server fails closed |

- **Acknowledgement:** `--ack-provider-terms brapi,unattributed` or `mcp.toml`. Acknowledged providers are served, and their licence block keeps `verified: false` and the notice.
- **Total withholding:** when every row of a request is withheld, the tool returns `PROVIDER_TERMS_NOT_ACKNOWLEDGED` with the provider list. It never returns partial values for withheld providers.
- **No vendor is known to forbid private, own-account AI use outright.** The vendors whose terms forbid *redistribution to third parties* (Brapi, and Tiingo/Finnhub per their manifests) are withheld by default, pending the human owner's ruling on the default exposure.

### 4.13 Dependencies (all must pass the unchanged `deny.toml`)

| Crate | Version | Licence | Justification |
|---|---|---|---|
| `rmcp` | `~3.12.1`, `default-features = false`, `["server", "macros", "transport-io"]` | Apache-2.0 | Official MCP SDK (§4.2) |
| `schemars` | `1` (same major as rmcp) | MIT | Input/output JSON Schemas |
| `serde`, `serde_json` | workspace | MIT OR Apache-2.0 | Envelope DTOs |
| `tokio` | `1.54`, `["rt-multi-thread", "macros", "io-std", "sync", "time"]` | MIT | Runtime, stdio, semaphore |
| `tokio-util` | `0.7` | MIT | `CancellationToken` |
| `tracing`, `tracing-subscriber` | `0.1`, `0.3` (`default-features = false`, `["fmt", "std"]`) | MIT | stderr structured logs |
| `jiff` | `1.1` (`default-features = false`, `["std"]`) | MIT OR Unlicense *(already in tree via core; `MIT` branch allowed)* | Time (never `chrono`) |
| `arrow-array`, `arrow-ipc`, `arrow-schema`, `arrow-select` | `60.2.0` | Apache-2.0 | Page slicing, Arrow IPC file export |
| `parquet` | `60.2.0` (`default-features = false`, `["arrow"]`) | Apache-2.0 | Parquet export |
| `sha2` | `0.11` | MIT OR Apache-2.0 | Args hash, export hash |
| `hmac` | `0.13` | MIT OR Apache-2.0 | Cursor sealing |
| `getrandom` | `0.4` | MIT OR Apache-2.0 | Cursor key, session id, export ids |
| `base64` | `0.23` | MIT OR Apache-2.0 | Cursor encoding |
| `toml` | `1.2` | MIT OR Apache-2.0 | `mcp.toml`, embedded provider terms |
| `thiserror` | `2` | MIT OR Apache-2.0 | Errors |
| `sentinel-core`, `sentinel-storage` | workspace | private | S1 edges |
| *dev:* `rmcp` | same, plus `["client", "transport-child-process"]` | Apache-2.0 | In-process and subprocess MCP clients |
| *dev:* `jsonschema` | `0.65`, **`default-features = false`** | MIT | Schema conformance. Defaults pull `reqwest` + `tls-aws-lc-rs` and are forbidden |
| *dev:* `proptest` | `1.12` | MIT OR Apache-2.0 | Argument fuzzing |
| *dev:* `tempfile`, `criterion` | `3`, `0.8` | MIT OR Apache-2.0 | Fixtures, benches |

The `cargo tree` gate (§6) fails if the **normal + build** graph of `sentinel-mcp` contains any of: `reqwest`, `hyper`, `axum`, `ureq`, `aws-lc-rs`, `aws-lc-sys`, `webpki-roots`, `jsonwebtoken`, `chrono`, `openssl`, `openssl-sys`, `native-tls`.

`chrono` may appear only transitively through `arrow-array`, as SPEC-0002 A2 allows. The gate therefore checks `chrono` as a **direct** dependency only, and checks the rest across the whole graph.

### 4.14 Verification Sources (fetched 2026-12-07)

- MCP versioning, current revision **2026-07-28**, era model: https://modelcontextprotocol.io/specification/versioning, https://modelcontextprotocol.io/specification/2026-07-28/basic/versioning
- 2026-07-28 changelog (stateless, `server/discover`, `resultType`, `CacheableResult`, deprecations): https://modelcontextprotocol.io/specification/2026-07-28/changelog
- stdio transport rules: https://modelcontextprotocol.io/specification/2026-07-28/basic/transports/stdio
- rmcp 3.12.1 (2026-12-02, Apache-2.0, MSRV 1.88, features and dependencies): https://crates.io/api/v1/crates/rmcp, https://docs.rs/crate/rmcp/3.12.1/source/Cargo.toml.orig, https://github.com/modelcontextprotocol/rust-sdk
- DuckDB security settings: https://duckdb.org/docs/current/operations_manual/securing_duckdb/overview
- Antigravity MCP config (`mcp_config.json`, stdio `command`): https://antigravity.google/docs/mcp
- EODHD AI use: https://eodhd.com/help/ai-tools · Brapi terms: https://brapi.dev/legal/terms-of-use · FRED API terms: https://fred.stlouisfed.org/docs/api/terms_of_use.html
- `jsonschema` 0.65 features: https://crates.io/api/v1/crates/jsonschema

---

## 5. Performance & RAM Budget

All numbers are measured in **release** mode on local fixtures, in-process over a `tokio::io::duplex` stdio transport, including JSON encode/decode. Each tool runs 20 warm-up and 200 measured iterations. The harness is `benches/tool_latency.rs` (`harness = false`). It prints `P95 <case> <ms> BUDGET <ms> PASS|FAIL` and exits non-zero on any FAIL.

| Case (fixture) | p95 ceiling |
|---|---|
| `tools/list`, `resources/list`, `server/discover` | **≤ 2 ms** |
| `sentinel_macro_series_pit`, `summary`, on a **10,000-observation series × 3 vintages** (30k rows) | **≤ 25 ms** |
| `sentinel_macro_series_pit`, `rows`, 1,000-row page of the same series | **≤ 30 ms** |
| `sentinel_prices_ohlcv`, `rows`, 1,000-bar page of a **100,000-bar** series, `split_adjusted`, 50 actions | **≤ 40 ms** |
| `sentinel_prices_ohlcv`, `summary` over 100,000 bars, `total_return` | **≤ 45 ms** |
| `sentinel_prices_ohlcv`, `export` of 100,000 bars: `arrow_ipc` / `parquet` | **≤ 80 ms / ≤ 150 ms** |
| `sentinel_corporate_actions` (500 events, one page) | **≤ 15 ms** |
| `sentinel_catalog_search` on a 5,000-entry catalog: warm (cached by fingerprint) / cold | **≤ 20 ms / ≤ 250 ms** |
| `sentinel_entity_resolve` / `sentinel_kpi_audited` / `sentinel_prediction_market_snapshot` (`FixtureDataSource`) | **≤ 10 / 20 / 30 ms** |
| Cold start: spawn binary, then the first `server/discover` response (20 spawns, subprocess) | **≤ 300 ms** |

- **Size caps:** each serialized tool result is ≤ **1 MiB**. A 1,000-bar OHLCV page is ≤ 160 KiB. A summary is ≤ 64 KiB.
- **RAM:**
  - DuckDB `memory_limit` defaults to **128 MB**, verified through SA-1 `effective_memory_limit_bytes`.
  - Process idle RSS is ≤ **64 MiB**.
  - Peak RSS during the 100k-bar Parquet export is ≤ **256 MiB**. This is measured by `tests/ram_budget.rs` through `/proc/self/status` `VmHWM` on Linux and `GetProcessMemoryInfo.PeakWorkingSetSize` on Windows. The test prints `RAM_BUDGET_SKIPPED_UNSUPPORTED_OS` on other OSes.
  - The combined desktop budget stays within 1,500 MB: desktop DuckDB is 256 MB and MCP is ≤ 256 MiB peak.
- **Binary size:** a stripped release `sentinel-mcp` on `x86_64-pc-windows-msvc` (workspace `lto = true`, `strip = true`) is ≤ **48 MiB**. The bundled DuckDB dominates.
- **Anti-regression:** after the first recorded baseline, no p95 may regress by more than **`+10%`**.

---

## 6. Deterministic Verification Commands

Run every command from the worktree root and record its literal output in `.sentinel/handoff.json`. No command may touch the network beyond `cargo deny`'s advisory DB fetch.

```bash
cargo check --workspace --all-targets
cargo clippy --workspace --all-targets -- -D warnings
cargo test -p sentinel-mcp
cargo test -p sentinel-mcp --test lookahead
cargo test -p sentinel-mcp --test golden_transcript
cargo test -p sentinel-mcp --test schema_conformance
cargo test -p sentinel-mcp --test fuzz_args
cargo test -p sentinel-mcp --test cmd_mcp_stdio
cargo test -p sentinel-mcp --release --test ram_budget
cargo bench -p sentinel-mcp --no-run
cargo bench -p sentinel-mcp --bench tool_latency
cargo build -p sentinel-mcp --release --bin sentinel-mcp
python3 -c "import pathlib,sys; p=[q for q in (pathlib.Path('target/release/sentinel-mcp.exe'),pathlib.Path('target/release/sentinel-mcp')) if q.exists()][0]; mib=p.stat().st_size/1048576; print(f'MCP_BINARY_MIB {mib:.2f}'); sys.exit(0 if mib<=48 else 1)"
cargo tree -p sentinel-mcp -e normal,build --target all --prefix none --format "{p}" | python3 -c "import sys; names={l.split()[0] for l in sys.stdin if l.strip()}; bad=sorted(names & {'reqwest','hyper','axum','ureq','aws-lc-rs','aws-lc-sys','webpki-roots','jsonwebtoken','openssl','openssl-sys','native-tls'}); assert not bad, f'FORBIDDEN_DEPS:{bad}'; print('MCP_DEP_TREE_OK')"
cargo tree -p sentinel-mcp -e normal --depth 1 --prefix none --format "{p}" | python3 -c "import sys; d=[l for l in sys.stdin if l.split() and l.split()[0]=='chrono']; assert not d, 'DIRECT_CHRONO'; print('MCP_NO_DIRECT_CHRONO_OK')"
python3 -c "import pathlib,re; src=[(p,p.read_text(encoding='utf-8')) for p in pathlib.Path('crates/sentinel-mcp/src').rglob('*.rs')]; bad=[str(p) for p,t in src if re.search(r'\b(Vault|get_secret|SecretString|SecretBytes|byok_vault|std::net|tokio::net|TcpStream|TcpListener|UdpSocket|println!|eprintln!|dbg!)', t)]; assert not bad, f'MCP_SOURCE_SCAN:{bad}'; print('MCP_SOURCE_SCAN_OK')"
cargo deny check
python3 tools/check_deps.py
python3 tools/check_deps.py --self-test
python3 tools/sentinel_progress.py --local
git checkout -- docs/progress.json docs/history.jsonl docs/progress.html Cargo.lock 2>/dev/null || true
```

---

## 7. Binary Acceptance Criteria

- [ ] **Pre-flight.** `crates/sentinel-mcp` is a workspace member. `tools/check_deps.py` carries the §4.1 `sentinel-mcp` row. SA-1, SA-2, SA-6, SA-7 and SA-8 exist on the branch base. If any is missing, the handoff says `BLOCKED: pre-flight` and nothing else is merged.
- [ ] **S1.** `python3 tools/check_deps.py` exits `0`, proving that `sentinel-mcp` depends only on `sentinel-core` + `sentinel-storage`, directly and transitively. `--self-test` passes. The `MCP_DEP_TREE_OK`, `MCP_NO_DIRECT_CHRONO_OK` and `MCP_SOURCE_SCAN_OK` lines are printed.
- [ ] **Dual-era protocol (`tests/cmd_mcp_stdio.rs`).** `fn cmd_mcp_stdio_roundtrip` spawns the real `sentinel-mcp` binary (`CARGO_BIN_EXE_sentinel-mcp`) over stdio and proves all of the following:
  - (a) a modern `server/discover` returns `supportedVersions ⊇ ["2026-07-28", "2025-11-25", "2025-06-18"]`;
  - (b) a modern `tools/call` with `_meta.protocolVersion = "2026-07-28"` succeeds without `initialize`;
  - (c) a fresh process accepts legacy `initialize` at `2025-11-25` and at `2025-06-18` and then serves `tools/list`;
  - (d) the unsupported version `1900-01-01` returns error `-32022` listing the supported versions;
  - (e) every stdout line parses as one JSON-RPC message;
  - (f) closing stdin exits the process with code `0` within 2 s.
- [ ] **Tool surface.** `tools/list` returns exactly the 9 tools of §4.5:
  - in the fixed order;
  - with names matching `^sentinel_[a-z0-9_]{2,55}$`;
  - each with `inputSchema`, `outputSchema` and `readOnlyHint: true`, `destructiveHint: false`, `openWorldHint: false`.
- [ ] **Schema conformance (`tests/schema_conformance.rs`).**
  - Every `inputSchema`/`outputSchema` and every published resource schema validates against the JSON Schema 2020-12 meta-schema.
  - Every `structuredContent` produced by the fixture suite (successes **and** `isError` results) validates against its tool's `outputSchema`.
  - Every input schema sets `additionalProperties: false`.
- [ ] **Golden transcripts (`tests/golden_transcript.rs`).** `tests/golden/modern_2026-07-28.jsonl` and `tests/golden/legacy_2025-11-25.jsonl` replay against the in-process server with a fixed `Clock`, a seeded RNG and fixture data. They match exactly after JSON canonicalization: object keys are sorted, and only `latency_us` is excluded.
- [ ] **No-panic fuzz (`tests/fuzz_args.rs`).**
  - proptest runs ≥ 10,000 cases of arbitrary JSON arguments per tool, plus ≥ 2,000 cases of arbitrary byte lines into the stdio reader.
  - Every case yields a JSON-RPC result or error. There are zero panics and zero process exits other than the documented 4 MiB-frame exit `3`.
- [ ] **D3 look-ahead (`tests/lookahead.rs`, fixtures written through `sentinel-storage` writers in a tempdir):**
  - (a) `sentinel_macro_series_pit` for January CPI (`known_at = 2025-02-12T13:30:00Z`) with `as_of = 2025-01-15T00:00:00Z` returns `total = 0`;
  - (b) revised PAYEMS at an `as_of` between the initial release and the benchmark revision returns **only** the initial vintage value;
  - (c) `sentinel_prices_ohlcv` never returns a bar with `ts > as_of`;
  - (d) a split with `known_at > as_of` is not applied in `split_adjusted`, and a dividend before its `ex_date` is not applied in `total_return`;
  - (e) a call with `as_of` omitted returns `AS_OF_REQUIRED`;
  - (f) the `"now"` value is resolved, echoed and pinned in the cursor;
  - (g) `raw`, `split_adjusted` and `total_return` produce distinct closes on the split fixture.
- [ ] **Provenance (D5).** Every successful data-tool result has `provenance.pit_enforced = true`, a 64-hex `dataset_fingerprint`, non-empty `sources[*].license`, `content_trust = "untrusted_data"` and a freshness badge equal to `FreshnessBadge::from_age` (or `S`) per §4.4 invariant 4. EOD fixtures yield `*`. A daily-OHLCV fixture whose last `known_at` is 5 days before `as_of` yields `S`/`STALE`.
- [ ] **Large results (S3/D4).**
  - `page_size = 1001` returns `INVALID_ARGUMENT`.
  - Default `summary` returns ≤ 12 sample rows.
  - Paging a 100,000-bar series with `page_size = 1000` returns exactly 100 pages whose concatenation equals the storage batch bit-for-bit.
  - Writing a new Parquet file between pages yields `CURSOR_STALE`.
  - A tampered cursor yields `CURSOR_INVALID`.
  - `mode: "export"` writes a Parquet/Arrow file under `<data_root>/mcp/exports/` whose SHA-256 matches `ExportRef.sha256` and which decodes to the same 100,000 rows. `absolute_path` starts with the canonical data root.
- [ ] **Fail-closed gaps.**
  - With `StorageDataSource`, `sentinel_entity_resolve` returns `DATASET_UNAVAILABLE` while still reporting `identifier_valid` and `normalized`. `sentinel_prediction_market_snapshot` returns `DATASET_UNAVAILABLE`, and `sentinel_kpi_audited` returns `PIT_UNSUPPORTED`.
  - With `FixtureDataSource`, all three return schema-valid data.
  - KPI rows carry `source_file_hash`, `literal_quote`, `page_number`, `review_status`, `known_at` and `vintage_id`, and never a raw `document_uri`.
- [ ] **Licensing.**
  - A fixture with `eodhd` + `brapi` + unattributed rows and no acknowledgement serves only the `eodhd` rows, with `withheld` listing `brapi` and `unattributed` row counts.
  - An all-`brapi` request returns `PROVIDER_TERMS_NOT_ACKNOWLEDGED`.
  - `--ack-provider-terms brapi` serves the `brapi` rows with `verified: false`.
  - The `fred_alfred` licence notice contains the mandated FRED® sentence.
- [ ] **Security (S5).**
  - (a) Captured stderr from the full suite contains no argument value, no fixture secret sentinel string (`sk-test-SENTINEL-CANARY`), and no absolute path outside the temp data root.
  - (b) Forced storage failures surface only as `INTERNAL` + `correlation_id`.
  - (c) The 21st call inside one second returns `RATE_LIMITED` with `retry_after_ms > 0`.
  - (d) A 5th concurrent call waits for a permit, and a call exceeding the 10 s timeout returns `TIMEOUT`.
  - (e) A KPI quote containing `U+202E` and C0 controls is returned sanitized, and the `text` summary block contains no data strings.
  - (f) An `export_id` of `../x` returns `-32602`.
- [ ] **Audit.** After N tool calls, the SA-8 `mcp_audit` table holds exactly N rows with `args_sha256` (64 hex), correct `rows_returned`/`rows_withheld`/`outcome_code`, and no raw argument text. An unwritable audit store at startup exits with code `2`.
- [ ] **Cancellation.** `notifications/cancelled` for an in-flight 100k-bar export stops work, and no response for that request id is ever written. The next request succeeds.
- [ ] **Performance.** `cargo bench -p sentinel-mcp --bench tool_latency` prints `PASS` for every §5 row. `tests/ram_budget.rs` passes the idle ≤ 64 MiB and peak ≤ 256 MiB checks, or prints the documented skip on an unsupported OS. The binary-size line prints `MCP_BINARY_MIB` ≤ 48.
- [ ] **Offline.** The source scan proves zero `std::net`/`tokio::net` usage, and the dependency tree has no HTTP crate. All tests pass with networking disabled.
- [ ] **Command status.** `fn cmd_mcp_stdio_roundtrip` exists under `crates/sentinel-mcp/tests/`. After the Architect promotes `#[sentinel_cmd(code = "MCP", ..., status = "Implemented")]` in `crates/sentinel-core/src/registry.rs`, `python3 tools/sentinel_progress.py --local` reports `MCP` as `Implemented` with no anomaly. That promotion is a cross-cutting edit, not part of this branch.
- [ ] Zero `.unwrap()`, `.expect()`, `println!`, `eprintln!`, `dbg!` or locks held across `.await` in production code (`cargo clippy -- -D warnings` exits `0`).
- [ ] All commands in Section 6 exit with code `0` and their literal outputs are recorded in `.sentinel/handoff.json`.
- [ ] `git diff --name-only` contains zero files outside Section 2 (`Scope & Ownership Boundary`).
- [ ] Zero unrelated auto-formatter churn outside lines changed for this Spec.
