# SPEC-0006: Single DataHub Pub/Sub, Tick-Coalescing Ring Buffer, tauri-specta Typed IPC & Apache Arrow IPC Bridge

- **Spec ID:** `SPEC-0006`
- **Status:** `Draft`
- **Execution Wave:** `Wave 3 (Parallel — 2 Agents)`
- **Model Routing (Implementer):** `Codex`
- **Model Routing (Reviewer):** `Claude Opus`
- **Depends On:** `SPEC-0001`, `SPEC-0002`, `SPEC-0003`, `SPEC-0005`
- **Target Subsystem(s):** `apps/desktop/src-tauri`, `apps/desktop/src/ipc`
- **Branch / Worktree Convention:** `feat/spec-0006-datahub-and-arrow-ipc`
- **Architectural References:** `docs/architecture/01-data-architecture-and-sources.md`, `docs/architecture/02-engineering-governance-and-ui.md`, `apps/desktop/AGENTS.md`

---

## 1. Goal

Implement Sentinel's unified pub/sub **DataHub** and binary IPC bridge spanning `apps/desktop/src-tauri/` and `apps/desktop/src/ipc/`: enforce single-flow canonical topic subscriptions (Rules **S4**, **D1–D5**), coalesce high-frequency market ticks inside a bounded Rust ring buffer at `16 ms` (60Hz) or `8 ms` (120Hz) flush cadence, expose strictly typed control commands via **`tauri-specta`**, and transport every analytical time-series/tabular payload exceeding **1,000 rows** exclusively via binary **Apache Arrow IPC** meeting the hard `< 8.33 ms` ceiling for 100,000 OHLCV bars.

---

## 2. Scope & Ownership Boundary

The implementing agent is authorized to create or modify **ONLY** the paths listed below inside an isolated Git Worktree. This Spec executes in parallel with `SPEC-0007` (`crates/sentinel-providers/src/stream/**`); touching any file outside this closed list is a blocking violation.

### Authorized Paths (Closed List)
- `apps/desktop/src-tauri/Cargo.toml`
- `apps/desktop/src-tauri/build.rs`
- `apps/desktop/src-tauri/tauri.conf.json`
- `apps/desktop/src-tauri/src/**`
- `apps/desktop/src-tauri/tests/**`
- `apps/desktop/src-tauri/benches/**`
- `apps/desktop/src/ipc/**`

### Protected / Read-Only Paths
- `/AGENTS.md`, `/CLAUDE.md`, `apps/desktop/AGENTS.md`, `crates/*/AGENTS.md`
- `Cargo.toml`, `Cargo.lock`, `deny.toml`, `rust-toolchain.toml`
- `apps/desktop/package.json`, `apps/desktop/tsconfig.json`, `apps/desktop/index.html`
- `apps/desktop/src/main.*`, `apps/desktop/src/styles/**`, `apps/desktop/src/shell/**`, `apps/desktop/src/command-bar/**`, `apps/desktop/src/registry/**`, `apps/desktop/src/telemetry/**`, `apps/desktop/src/widgets/**`
- `crates/**`, `tools/**`
- `docs/architecture/**`, `docs/progress.json`, `docs/history.jsonl`, `docs/progress.html`
- `specs/**`, `.sentinel/**`

> **Parallel Worktree Hygiene:** Do NOT commit `Cargo.lock` or `docs/progress.*` inside this Wave 3 branch.

---

## 3. Out of Scope

- Importing `sentinel-providers` or any external HTTP/WebSocket client crate (`reqwest`, `hyper`, `ureq`, `tokio-tungstenite`) into `apps/desktop/src-tauri` — **strictly forbidden by Rule S1** (`python3 tools/check_deps.py` must pass).
- Implementing external vendor streaming connectors (`SPEC-0007`, Wave 3) or global providers (`SPEC-0010`, Wave 4).
- Modifying shell UI components, CSS tokens, or command-bar UI (`SPEC-0005`).
- Implementing `DES`, `G`/`GIP`, or `QM` visual widgets (`SPEC-0008`, Wave 4).
- Implementing the Python `uv` worker pool (`SPEC-0009`, Wave 4).

---

## 4. Contracts & Types

### 4.1 Unidirectional Dependency Isolation (Rule S1)

- `apps/desktop/src-tauri/Cargo.toml` MAY depend ONLY on `sentinel-core`, `sentinel-storage`, `sentinel-bquant` (optional trait hook), `tauri`, `tauri-specta`, `specta`, `specta-typescript`, `arrow-array`, `arrow-ipc`, `arrow-schema`, `tokio`, `tracing`, `serde`, `thiserror`.
- Ingestion producers push events into the DataHub exclusively via the `sentinel_core::DataHubPublisher` trait interface (injected by an external/binary host or loopback local bus — NEVER by importing `sentinel-providers` inside `apps/desktop/src-tauri`).

### 4.2 Single DataHub Pub/Sub & Tick-Coalescing Ring Buffer (`apps/desktop/src-tauri/src/datahub/`)

- **Canonical Topic Enforcement (Rules S4, D1, D2):**
  - `DataHubBroker` validates every publish and subscribe call against `sentinel_core::DataHubTopic` (`market:quote:<FIGI>`, `market:book:<FIGI>`, `market:trade:<FIGI>`, `macro:pit:<SERIES>`, `prediction:book:<ID>`, `provider:health:<ID>`). Rejects raw unnormalized tickers at publish boundary.
  - Read-only subscriptions: UI clients receive a `SubscriptionId` and read-only stream frames; panels never maintain parallel caches.
- **Bounded Tick-Coalescing Ring Buffer (`ring_buffer.rs`):**
  - Aggregates incoming `MarketTickEnvelope` updates per canonical `(DataHubTopic, Figi)` over configurable flush interval: **`16 ms`** (60Hz default) or **`8 ms`** (120Hz high-refresh mode), coalescing e.g. 500 tps across 12 panels into ~8.33 ticks/batch per flush.
  - Uses bounded capacity per `TopicPolicy` (`drop_oldest: true` on overflow with structured counter increment — zero unbounded heap growth, zero mutex held across `.await` per Rule S2).
  - Emits one compact **Apache Arrow IPC** `RecordBatch` per flush tick instead of per-tick DOM/JSON events.
- **Freshness Watchdog (Rule D5):**
  - Continuously computes `FreshnessBadge` (`A` < 1 min, `L` 1–20 min, `S`/`STALE` on silence > 30 s or stale quote, `*` for EOD) and attaches badge metadata to every flushed frame.

### 4.3 Typed Control Commands via `tauri-specta` (`src-tauri/src/commands/`, `src/ipc/bindings.ts` — Rule S3)

All control-plane IPC commands MUST be exported with `#[specta::specta]` and generate `apps/desktop/src/ipc/bindings.ts`:

- `subscribe_topic(topic: String) -> Result<SubscriptionHandle, IpcError>`
- `unsubscribe_topic(handle_id: u64) -> Result<(), IpcError>`
- `set_coalesce_interval_ms(interval_ms: u16) -> Result<(), IpcError>` *(strictly validates `8` or `16` ms)*
- `parse_and_resolve_command(raw_input: String) -> Result<CommandResolutionDto, IpcError>`
- `get_storage_health() -> Result<StorageHealthDto, IpcError>`
- `get_workspace_layout(profile_name: String) -> Result<Option<String>, IpcError>`
- `save_workspace_layout(profile_name: String, layout_json: String) -> Result<(), IpcError>`
- `list_byok_metadata() -> Result<Vec<SecretMetadataDto>, IpcError>` *(metadata only — NEVER returns decrypted API keys to WebView, Rule S5!)*

### 4.4 Binary Apache Arrow IPC Analytical Transport (`src-tauri/src/arrow_ipc.rs`, `src/ipc/arrow_client.ts` — Rules S3, D4)

- **Hard Anti-JSON Guard:** Any query or stream response exceeding **1,000 rows** MUST travel exclusively as binary **Apache Arrow IPC Stream** bytes (`tauri::ipc::Response::new(arrow_ipc_bytes)` or custom binary protocol `sentinel-arrow://` / Tauri binary `Channel<InvokeResponseBody>`). Attempting to route >1,000 rows through JSON serialization MUST fail deterministically with `IpcError::JsonAnalyticalPayloadForbidden`.
- Analytical binary Tauri endpoints:
  - `fetch_ohlcv_arrow(figi: String, start_ns: i64, end_ns: i64, mode: PriceAdjustmentMode, as_of_utc: String) -> Result<tauri::ipc::Response, IpcError>` *(calls `sentinel-storage` read -> `sentinel-core::compute_adjusted_ohlcv` -> Arrow IPC stream bytes)*
  - `fetch_macro_pit_arrow(series_id: String, as_of_utc: String, include_preliminary: bool) -> Result<tauri::ipc::Response, IpcError>` *(enforces mandatory `as_of_date`, Rule D3)*
- **Frontend Adapter (`apps/desktop/src/ipc/index.ts`):**
  - Implements `DataHubClient` exported by `apps/desktop/src/registry/contracts.ts` (automatically discovered by `SPEC-0005`'s `bootstrap.ts` without modifying `src/shell/**` or `main.*`).
  - *(SPEC-0005 Amendment A2)* MUST export `createDataHubClient(): DataHubClient`; `queryArrowBatch` receives the frozen `ArrowQueryRequest` union (`kind: 'ohlcv' | 'macro_pit'`, `bigint` ns bounds, mandatory `asOfUtc`) and maps it onto `fetch_ohlcv_arrow` / `fetch_macro_pit_arrow`.
  - Delivers raw `ArrayBuffer` Arrow IPC payloads directly with zero JSON decoding and exposes transferable buffer handoff (`postMessage(buf, [buf])`) for Wave 4 Web Workers (`SPEC-0008`).
  - Zero `console.log` calls (uses `../telemetry/logger`).

---

## 5. Performance & RAM Budget

- **100,000 OHLCV bars (6×8 bytes/row = 48 bytes/row, ~4.58 MB Arrow IPC payload)** Rust serialize + IPC binary transport + TypeScript Arrow buffer ingest: **hard ceiling < 8.33 ms** (design target **~1.83 ms**; Criterion + IPC benchmark fixture in `apps/desktop/src-tauri/benches/arrow_ipc_bench.rs`).
- **Tick-coalescing ring buffer under 500 ticks/sec across 12 canonical topics:** flush cycle p95 **< 0.5 ms**, bounded ring-buffer RAM **<= 8 MB**, zero dropped control commands.
- **Anti-regression gate:** Benchmark metrics MUST NOT regress by more than **`+10%`**.
- **Tauri bundle budget:** Monitor release binary/bundle footprint against the `< 50 MB` operational SLA.

---

## 6. Deterministic Verification Commands

Run every command from the worktree root and record literal outputs in `.sentinel/handoff.json`:

```bash
cargo check --workspace --all-targets
cargo clippy --workspace --all-targets -- -D warnings
cargo test -p sentinel-desktop
cargo bench -p sentinel-desktop --no-run
cargo deny check
python3 tools/check_deps.py
npm --prefix apps/desktop run typecheck
npm --prefix apps/desktop run test
npm --prefix apps/desktop run build
python3 -c "import pathlib, re; bad=[str(p) for p in pathlib.Path('apps/desktop/src/ipc').rglob('*.ts') if re.search(r'\bconsole\.log\s*\(', p.read_text(encoding='utf-8'))]; assert not bad, f'CONSOLE_LOG:{bad}'; print('IPC_NO_CONSOLE_LOG_OK')"
python3 tools/sentinel_progress.py --local
git checkout -- docs/progress.json docs/history.jsonl docs/progress.html Cargo.lock 2>/dev/null || true
```

---

## 7. Binary Acceptance Criteria

- [ ] `python3 tools/check_deps.py` exits `0` proving `apps/desktop/src-tauri` has **zero** dependency on `sentinel-providers` or direct HTTP/WS crates (`reqwest`, `hyper`, `ureq`).
- [ ] Unit/integration tests prove `DataHubBroker` rejects non-canonical topic names, enforces `TopicPolicy`, transitions freshness badges to `S`/`STALE` on >30 s silence, and coalesces 500 tps across 12 topics into `16 ms` / `8 ms` binary Arrow IPC batches with bounded RAM.
- [ ] `tauri-specta` export test verifies `apps/desktop/src/ipc/bindings.ts` is strictly in sync with Rust control command signatures and compiles under `npm --prefix apps/desktop run typecheck`.
- [ ] Benchmark + integration test proves 100,000 OHLCV bars (6×8 bytes/row) serialize and deserialize across the Arrow IPC boundary in **< 8.33 ms** with exact numeric fidelity.
- [ ] Negative test proves attempting to return >1,000 analytical rows via JSON fails with `IpcError::JsonAnalyticalPayloadForbidden`, and `list_byok_metadata` never exposes plaintext secret values.
- [ ] `apps/desktop/src/ipc/index.ts` implements `DataHubClient` cleanly with zero edits to `apps/desktop/src/shell/**`, `command-bar/**`, `registry/**`, or `main.*`.
- [ ] Zero `.unwrap()`, `.expect()`, `println!`, `dbg!`, locks held across `.await`, or `console.log` in production code.
- [ ] All commands in Section 6 exit with code `0` and literal outputs are recorded in `.sentinel/handoff.json`.
- [ ] `git diff --name-only` contains zero files outside Section 2 (`Scope & Ownership Boundary`).
- [ ] Zero unrelated auto-formatter churn outside lines changed for this Spec.
