# SPEC-0007: Real-Time Streaming Providers (Polymarket, Kalshi, Binance/Hyperliquid Perps, Finnhub WS) & Local Recorder

- **Spec ID:** `SPEC-0007`
- **Status:** `Draft`
- **Execution Wave:** `Wave 3 (Parallel — 2 Agents)`
- **Model Routing (Implementer):** `Claude Sonnet`
- **Model Routing (Reviewer):** `Codex`
- **Depends On:** `SPEC-0001`, `SPEC-0002`, `SPEC-0004`
- **Target Subsystem(s):** `crates/sentinel-providers/src/stream`
- **Branch / Worktree Convention:** `feat/spec-0007-realtime-streaming-providers`
- **Architectural References:** `docs/architecture/01-data-architecture-and-sources.md`, `docs/architecture/02-engineering-governance-and-ui.md`, `crates/sentinel-providers/AGENTS.md`

---

## 1. Goal

Implement Sentinel's low-latency WebSocket streaming ingestion layer inside `crates/sentinel-providers/src/stream/` powered by **`sonic-rs`** SIMD JSON parsing, covering **Polymarket** (CLOB WS + Gamma + Data API `/v2`), **Kalshi** (Ed25519 / RSA-PSS signed WS), crypto **Perps** (**Binance** and **Hyperliquid** with tick-size, funding-rate, and lot-unit normalization), and **Finnhub Free WS** (hard 50-symbol cap), paired with a lightweight local Zstd/Parquet microstructure & prediction-market snapshot+delta recorder.

---

## 2. Scope & Ownership Boundary

The implementing agent is authorized to create or modify **ONLY** files inside `crates/sentinel-providers/src/stream/**` within an isolated Git Worktree. This Spec executes in parallel with `SPEC-0006` (`apps/desktop/src-tauri/**` and `apps/desktop/src/ipc/**`) and plugs into `sentinel-providers` automatically via `SPEC-0004`'s `build.rs` conditional `#[cfg(sentinel_has_stream)] pub mod stream;` hook — requiring **zero** edits to `Cargo.toml` or `src/lib.rs`.

### Authorized Paths (Closed List)
- `crates/sentinel-providers/src/stream/**`
  - `crates/sentinel-providers/src/stream/mod.rs`
  - `crates/sentinel-providers/src/stream/ws_supervisor.rs`
  - `crates/sentinel-providers/src/stream/polymarket/**` *(including `provider.toml`)*
  - `crates/sentinel-providers/src/stream/kalshi/**` *(including `provider.toml`)*
  - `crates/sentinel-providers/src/stream/perps/**` *(Binance & Hyperliquid + per-venue `provider.toml`)*
  - `crates/sentinel-providers/src/stream/finnhub/**` *(including `provider.toml`)*
  - `crates/sentinel-providers/src/stream/recorder/**` *(local Zstd/Parquet snapshot+delta recorder)*
  - `crates/sentinel-providers/src/stream/fixtures/**` *(recorded offline JSON/WS contract test fixtures)*

### Protected / Read-Only Paths
- `/AGENTS.md`, `/CLAUDE.md`, `crates/sentinel-providers/AGENTS.md`, `crates/*/AGENTS.md`, `apps/desktop/AGENTS.md`
- `crates/sentinel-providers/Cargo.toml`, `crates/sentinel-providers/build.rs`, `crates/sentinel-providers/src/lib.rs`
- `crates/sentinel-providers/src/rate_limit/**`, `crates/sentinel-providers/src/http/**`, `crates/sentinel-providers/src/official/**`, `crates/sentinel-providers/src/brapi/**`, `crates/sentinel-providers/src/global/**`
- `Cargo.toml`, `Cargo.lock`, `deny.toml`, `rust-toolchain.toml`
- `crates/sentinel-core/**`, `crates/sentinel-storage/**`, `crates/sentinel-bquant/**`, `apps/desktop/**`, `tools/**`
- `docs/architecture/**`, `docs/progress.json`, `docs/history.jsonl`, `docs/progress.html`
- `specs/**`, `.sentinel/**`

---

## 3. Out of Scope

- Modifying `crates/sentinel-providers/Cargo.toml` or `src/lib.rs` (all required crates and conditional `pub mod stream;` are pre-wired by `SPEC-0004`).
- Importing `sentinel-storage` into `sentinel-providers` (strictly forbidden by Rule **S1**; the local recorder writes immutable Zstd/Parquet segments directly via `arrow`/`parquet`/`zstd` using `sentinel_core::parquet_partition_path`).
- Tauri DataHub broker or desktop IPC wiring (`SPEC-0006`, Wave 3).
- Global EOD/filings providers EODHD, Tiingo, SEC EDGAR, CVM (`SPEC-0010`, Wave 4).
- Trading order submission / execution routing (strictly read-only market data ingestion).

---

## 4. Contracts & Types

All streaming connectors MUST parse frames with **`sonic-rs`**, route REST discovery/resync calls through `SPEC-0004`'s `HttpGateway` + `RateLimiter`, convert raw venue identifiers to canonical `sentinel-core` IDs at ingestion (Rule **D1**), publish normalized envelopes via `sentinel_core::DataHubPublisher` (Rule **D2**), tag explicit `FreshnessBadge` states (Rule **D5**), and obey Rules **S2** & **S5** (zero `.unwrap()`, `.expect()`, `println!`, `dbg!`, or credential leaks).

### 4.1 Resilient WebSocket Supervisor (`src/stream/ws_supervisor.rs`)

- Manages connection lifecycle over `tokio-tungstenite` (rustls):
  - Configurable client heartbeat interval (e.g., `10 s` `PING` for Polymarket).
  - Exponential backoff reconnect with randomized jitter on disconnect/error.
  - **>30 s Silence Staleness Rule (`crates/sentinel-providers/AGENTS.md` §3):** If an active stream emits zero data frames for `> 30 s`, immediately publish `FreshnessBadge::Stale` (`S`) for affected topics, force reconnect, and execute a **mandatory REST snapshot resync** before resuming delta application.

### 4.2 Polymarket Connector (`src/stream/polymarket/` + `provider.toml`)

- `protocols = ["Rest", "Ws"]`, `pit_vintages = false`, `byok_required = false`, `commercial_redistribution_allowed = true`.
- Integrates **Gamma API** (`gamma-api.polymarket.com`) for event/market discovery, **CLOB WebSocket** (`clob.polymarket.com`) with **10 s client `PING`** and mandatory `custom_feature_enabled: true` subscription flag (enabling `best_bid_ask` and `market_resolved` events), and **Data API `/v2` exclusively**.
- **Mandatory Quirk Guards:**
  - Compile-time / unit-tested assertion blocking any `/v1` Data API endpoint path (deprecated Nov 2026 -> HTTP 410).
  - Handles both `version=v2` (`positionIds`) and legacy `clobTokenIds` market identifiers.
  - Feeds REST latencies into `LatencyAdaptivePacer` to self-throttle before Cloudflare silent latency degradation spikes.
  - Executes mandatory REST `/book` snapshot resync upon every WS reconnect (no WS replay).

### 4.3 Kalshi Connector (`src/stream/kalshi/` + `provider.toml`)

- `protocols = ["Rest", "Ws"]`, `pit_vintages = false`, `byok_required = true` (for authenticated WS handshake; public REST market/orderbook read supported), `commercial_redistribution_allowed = true`.
- Implements signed WebSocket handshake headers (`wss://external-api-ws.kalshi.com/trade-api/ws/v2`) supporting **Ed25519 (default)** and **RSA-PSS** signing keys loaded from redacted in-memory credentials (zero key material logged).
- Integrates `ContinuousTokenBucket` (separate Read/Write buckets; Basic tier `200 read tokens/s`, default `10 tokens/req`) with exponential backoff + jitter starting at `50 ms` on HTTP 429 (without requiring `Retry-After`).

### 4.4 Crypto Perpetuals Connectors: Binance & Hyperliquid (`src/stream/perps/` + per-venue `provider.toml`)

- `binance/provider.toml` and `hyperliquid/provider.toml`: `protocols = ["Rest", "Ws"]`, `asset_classes = ["Perp", "Cc"]`, `byok_required = false`, `commercial_redistribution_allowed = true`.
- Ingests real-time trades, L2 orderbooks, open interest, funding rates, liquidations, and Hyperliquid on-chain transparent book/whale-level signals.
- **Mandatory Microstructure Normalizer (`src/stream/perps/normalize.rs`):**
  1. **Exact Venue Tick Size Preservation:** Stores venue-native tick rules (e.g., Hyperliquid **5 significant digits** rule producing `$1.00` tick at BTC `$78,000` vs `$0.10` on Binance) — never rounds or fabricates sub-tick quotes.
  2. **Funding Rate Normalization:** Stores raw funding rate + original settlement interval (`8h` on Binance, `1h` on Hyperliquid, `4h` on special contracts) AND computes canonical **8h-equivalent rate** and **annualized APR**.
  3. **Contract & Lot Unit Normalization:** Converts multiplied tickers (`1000PEPE`, `kPEPE`, `1MBABYDOGE`) and USD-notional sizes into exact **base-asset units** and **unit price per coin**.

### 4.5 Finnhub Free WebSocket Connector (`src/stream/finnhub/` + `provider.toml`)

- `protocols = ["Rest", "Ws"]`, `asset_classes = ["Eq"]`, `byok_required = true`, `commercial_redistribution_allowed = false` *(personal/non-commercial BYOK isolation enforced per `crates/sentinel-providers/AGENTS.md` §4)*.
- Enforces hard **50 simultaneous symbol subscription cap** (`StreamError::SubscriptionLimitExceeded { max: 50, requested }` if exceeded) and `60 req/min` (`30/s` burst) REST rate limit.
- Normalizes live US trade frames to canonical `Figi` via `EntityResolver` and tags freshness `FreshnessBadge::Live` (`A`).

### 4.6 Local Microstructure & Prediction Market Recorder (`src/stream/recorder/`)

- Async bounded-channel recorder persisting periodic full L2 **orderbook snapshots + incremental deltas + trade ticks** from Polymarket, Kalshi, Binance, and Hyperliquid into immutable **Zstd-compressed Apache Parquet** segment files partitioned by `asset_class`, `venue`, and UTC `date` (via `sentinel_core::parquet_partition_path` — zero dependency on `sentinel-storage`).
- Atomic segment rotation by row count or time interval (write `.tmp` -> fsync -> rename `.parquet`) preventing corrupted partial files on process termination.
- Includes deterministic replay helper `reconstruct_book_from_segments(...)` proving recorded snapshots + deltas reproduce exact book depth (preserving historical orderbooks that Polymarket discards after market resolution).

---

## 5. Performance & RAM Budget

- **`sonic-rs` WS frame parse + microstructure normalization:** **>= 50,000 frames/sec** per core (**< 20 µs** p95 per frame on recorded Polymarket/Binance/Hyperliquid fixture), avoiding unnecessary `.clone()` on hot paths.
- **Local Zstd/Parquet recorder:** non-blocking bounded async buffer **<= 32 MB RAM**, zero dropped frames under **2,000 msgs/sec** synthetic burst, Zstd compression ratio **>= 3.0x** on L2 delta fixtures.
- **Offline determinism:** 100% of unit and contract tests run offline using local loopback mock WS/HTTP servers and recorded fixtures (zero live network calls in CI).

---

## 6. Deterministic Verification Commands

Run every command from the worktree root and record literal outputs in `.sentinel/handoff.json`:

```bash
cargo check --workspace --all-targets
cargo clippy --workspace --all-targets -- -D warnings
cargo test -p sentinel-providers stream::
cargo test --workspace
cargo deny check
python3 tools/check_deps.py
python3 tools/sentinel_progress.py --local
git checkout -- docs/progress.json docs/history.jsonl docs/progress.html Cargo.lock 2>/dev/null || true
```

---

## 7. Binary Acceptance Criteria

- [ ] `crates/sentinel-providers/src/stream/mod.rs` is automatically compiled via `SPEC-0004`'s `build.rs` hook with **zero** modifications to `Cargo.toml` or `src/lib.rs`.
- [ ] `python3 tools/check_deps.py` exits `0` proving `sentinel-providers` has zero dependency on `sentinel-storage`, `sentinel-bquant`, or `tauri`.
- [ ] Valid `provider.toml` manifests exist and pass schema validation for all 5 streaming connectors (`polymarket`, `kalshi`, `binance`, `hyperliquid`, `finnhub`), with `finnhub` explicitly declaring `commercial_redistribution_allowed = false`.
- [ ] Offline loopback WS/HTTP contract tests verify:
  - Polymarket sends `10 s` `PING`, sets `custom_feature_enabled: true`, rejects `/v1` Data API paths, and performs REST `/book` resync after simulated disconnect or `> 30 s` silence.
  - Kalshi produces valid Ed25519 (default) and RSA-PSS signed WS handshake headers and applies exponential jitter backoff from `50 ms` on HTTP 429.
  - Perps normalizer preserves Hyperliquid 5-sig-fig tick size (`$1.00` @ BTC `$78k` vs `$0.10` Binance), converts `1h`/`8h` funding to exact `8h`-equivalent and annualized APR, and normalizes `1000PEPE` to base units.
  - Finnhub enforces the hard `50`-symbol subscription cap and never logs the BYOK API token.
- [ ] Local Zstd/Parquet recorder test writes snapshot + delta segments, verifies atomic rotation + compression ratio, and deterministically reconstructs exact L2 orderbook state from disk.
- [ ] Hot-path `sonic-rs` parsing benchmark/test confirms `< 20 µs` p95 per WS frame and zero `.unwrap()`, `.expect()`, `println!`, `dbg!`, or locks held across `.await`.
- [ ] All commands in Section 6 exit with code `0` and literal outputs are recorded in `.sentinel/handoff.json`.
- [ ] `git diff --name-only` contains **ONLY** files under `crates/sentinel-providers/src/stream/**`.
- [ ] Zero unrelated auto-formatter churn outside lines changed for this Spec.
