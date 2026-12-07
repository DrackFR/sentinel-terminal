# SPEC-0004: Resilient Ingestion Engine, GCRA/Token Bucket Rate Limiter, Free Official Connectors & Brapi Pro

- **Spec ID:** `SPEC-0004`
- **Status:** `Draft`
- **Execution Wave:** `Wave 2 (Parallel — 3 Agents)`
- **Model Routing (Implementer):** `Claude Sonnet`
- **Model Routing (Reviewer):** `Codex`
- **Depends On:** `SPEC-0001`, `SPEC-0002`
- **Target Subsystem(s):** `crates/sentinel-providers` (base engine, official free sources, Brapi Pro)
- **Branch / Worktree Convention:** `feat/spec-0004-providers-base-and-brapi`
- **Architectural References:** `docs/architecture/01-data-architecture-and-sources.md`, `docs/architecture/02-engineering-governance-and-ui.md`, `crates/sentinel-providers/AGENTS.md`

---

## 1. Goal

Build Sentinel's centralized data ingestion engine inside `crates/sentinel-providers` featuring a multi-strategy **GCRA / continuous Token Bucket** rate limiter, declarative `provider.toml` manifest loader/validator, resilient HTTP/2 gateway, four official zero-cost connectors (**B3 COTAHIST**, **BCB SGS/Olinda**, **IBGE SIDRA**, **FRED/ALFRED**), and the **Brapi Pro** B3 connector — while pre-wiring `Cargo.toml`, `build.rs`, and `lib.rs` conditional module hooks so Wave 3 (`SPEC-0007`) and Wave 4 (`SPEC-0010`) plug in with zero merge conflicts.

---

## 2. Scope & Ownership Boundary

The implementing agent is authorized to create or modify **ONLY** the paths listed below inside an isolated Git Worktree. This Spec executes in parallel with `SPEC-0003` and `SPEC-0005`, and leaves `src/stream/**` (`SPEC-0007`) and `src/global/**` (`SPEC-0010`) completely untouched.

### Authorized Paths (Closed List)
- `crates/sentinel-providers/Cargo.toml`
- `crates/sentinel-providers/build.rs`
- `crates/sentinel-providers/src/lib.rs`
- `crates/sentinel-providers/src/error.rs`
- `crates/sentinel-providers/src/manifest.rs`
- `crates/sentinel-providers/src/rate_limit/**`
- `crates/sentinel-providers/src/http/**`
- `crates/sentinel-providers/src/registry/**`
- `crates/sentinel-providers/src/official/**` *(B3 COTAHIST, BCB SGS/Olinda, IBGE SIDRA, FRED/ALFRED + per-connector `provider.toml`)*
- `crates/sentinel-providers/src/brapi/**` *(Brapi Pro + `provider.toml`)*
- `crates/sentinel-providers/tests/**`
- `crates/sentinel-providers/benches/**`

### Explicitly Reserved (DO NOT CREATE OR MODIFY)
- `crates/sentinel-providers/src/stream/**` *(Reserved exclusively for `SPEC-0007`, Wave 3)*
- `crates/sentinel-providers/src/global/**` *(Reserved exclusively for `SPEC-0010`, Wave 4)*

### Protected / Read-Only Paths
- `/AGENTS.md`, `/CLAUDE.md`, `crates/sentinel-providers/AGENTS.md`, `crates/*/AGENTS.md`, `apps/desktop/AGENTS.md`
- `Cargo.toml`, `Cargo.lock`, `deny.toml`, `rust-toolchain.toml`
- `crates/sentinel-core/**`, `crates/sentinel-storage/**`, `crates/sentinel-bquant/**`, `apps/desktop/**`, `tools/**`
- `docs/architecture/**`, `docs/progress.json`, `docs/history.jsonl`, `docs/progress.html`
- `specs/**`, `.sentinel/**`

> **Amendment A1 (2026-12-07, Architect — Wave 2 pre-flight):**
> - **Time types:** carry over SPEC-0002 A2 — `jiff` 1.x everywhere; `sentinel-providers` MUST NOT depend on `chrono` directly (RUSTSEC-2026-0543).
> - **TLS without non-allowlisted licenses:** `reqwest` 0.13's `rustls` feature pulls `aws-lc-rs`/`aws-lc-sys` (OpenSSL-licensed) and `webpki-roots` is CDLA-Permissive-2.0; neither is in the `deny.toml` allowlist. Use `reqwest` with `rustls-no-provider` + `http2` + `gzip`, `rustls` with the `ring` crypto provider, and platform/native root verification; configure `tokio-tungstenite` the same way (no `rustls-tls-webpki-roots`).
> - **`rsa` >= 0.10** (RUSTSEC-2023-0071 is patched in 0.10.0). `arrow`/`parquet` MUST be major 60 to match `sentinel-core`.
> - **Every pre-declared dependency must pass the unchanged `deny.toml`.** If one cannot, omit it, record it in the handoff `open_risks`, and leave it for the Wave 3/4 Spec to add with an Architect amendment. Do NOT edit `deny.toml`.
> - **BYOK secrets (Rule S1):** `SecretString` lives in `sentinel-storage` (SPEC-0003), which `sentinel-providers` must never import. Define a crate-local zeroize-on-drop secret wrapper in `src/http/` whose `Debug`/`Display` print `"[REDACTED]"`; the desktop composition root (SPEC-0006) bridges vault secrets into it.
>
> **Amendment A2 (2026-12-07, Architect — implementation finding):** `reqwest` 0.13's `rustls-no-provider` still pulls `rustls-platform-verifier` → `webpki-root-certs` (CDLA-Permissive-2.0, wasm32/android targets), which `cargo deny` evaluates across all targets and rejects. The accepted configuration is therefore **`reqwest` 0.12.x with `rustls-tls-native-roots` (ring provider), `http2`, `gzip`** and `tokio-tungstenite` with `rustls-tls-native-roots`. Moving to 0.13 requires a human license decision on CDLA-Permissive-2.0.
>
> **Amendment A3 (2026-12-07, Architect — review round 1):**
> - **Bitemporal stamping for sources without a vintage API (BCB SGS/Olinda, IBGE SIDRA, Brapi corporate actions lacking `approvedOn`) — Rule D3:** `known_at` is the **first-capture instant** taken from an injectable clock at ingestion, NEVER the caller's `as_of_date` or any request parameter. `vintage_id` MUST distinguish same-day revisions (e.g. capture timestamp + SHA-256 of the canonical value). Consequence (documented, accepted): historical point-in-time queries before the first capture return nothing for these sources; release-calendar backfill (IBGE calendar) is deferred to a later Spec. ALFRED keeps vendor `realtime_start`/`realtime_end`, with a finite inclusive end date converted to the **next** UTC midnight (core treats `realtime_end` as exclusive) and `9999-12-31` mapped to `None`.
> - **BCB preliminary month:** the "current unfinished month" is evaluated in `America/Sao_Paulo` via `jiff` time zones (bundled tzdb for cross-platform determinism).
> - **Brapi ex-date:** use the vendor ex-date when present; otherwise derive it as the next **B3 trading session** after `lastDatePrior` using a deterministic B3 holiday calendar (fixed national holidays incl. Nov 20, Dec 24/31 closures, and Easter-derived Carnival Mon/Tue, Good Friday, Corpus Christi). Never "next weekday".
> - **Forward-compat for Waves 3–4 (no `Cargo.toml`/`http`/`error.rs` edits later):** pre-declare `futures-util` (WebSocket `StreamExt`/`SinkExt`), enable `parquet`'s `zstd` feature, add a validated non-auth `User-Agent` override to `HttpGateway` (SEC EDGAR contact header, SPEC-0010) and a `ProviderError::InvalidConfig` variant.
> - **Gateway hardening (Rule S5):** automatic redirects and `Referer` disabled; credential-bearing URLs/queries never appear in `Debug`, errors, or transport diagnostics.
>
> **Parallel Worktree Hygiene:** Do NOT commit `Cargo.lock` or `docs/progress.*` inside this Wave 2 branch.

---

## 3. Out of Scope

- WebSocket real-time streaming connectors (`Polymarket`, `Kalshi`, `Binance`, `Hyperliquid`, `Finnhub`) and the local stream recorder (`SPEC-0007`, Wave 3).
- Global paid/filings connectors (`EODHD`, `Tiingo`, `SEC EDGAR`, `CVM Dados Abertos`) (`SPEC-0010`, Wave 4).
- DuckDB/Parquet/SQLite persistence or AES-256-GCM vault implementation (`SPEC-0003`); `sentinel-providers` MUST NOT depend on `sentinel-storage` (Rule S1).
- Any UI or Tauri shell imports (`SPEC-0005`, `SPEC-0006`, `SPEC-0008`).
- Authenticated scraping or bypassing paywalls/clickwrap terms (strictly forbidden by `crates/sentinel-providers/AGENTS.md`).

---

## 4. Contracts & Types

### 4.1 Zero-Conflict Conditional Module Wiring for Waves 3 & 4 (`build.rs`, `src/lib.rs`, `Cargo.toml`)

To allow `SPEC-0007` (`src/stream/**`) and `SPEC-0010` (`src/global/**`) to compile and test cleanly without touching `Cargo.toml` or `src/lib.rs`:

1. `crates/sentinel-providers/build.rs` (using `std::io::Write` to `stdout`, never `println!`, so `clippy::print_stdout = "deny"` remains satisfied with zero `#[allow]`):
   - Emits `cargo::rustc-check-cfg=cfg(sentinel_has_stream)` and `cargo::rustc-check-cfg=cfg(sentinel_has_global)`.
   - Emits `cargo::rerun-if-changed=src/stream/mod.rs` and `cargo::rerun-if-changed=src/global/mod.rs`.
   - Emits `cargo::rustc-cfg=sentinel_has_stream` iff `src/stream/mod.rs` exists; `cargo::rustc-cfg=sentinel_has_global` iff `src/global/mod.rs` exists.
2. `crates/sentinel-providers/src/lib.rs` declares:
   ```rust
   #[cfg(sentinel_has_stream)]
   pub mod stream;
   #[cfg(sentinel_has_global)]
   pub mod global;
   ```
3. `crates/sentinel-providers/Cargo.toml` pre-declares permissive (MIT/Apache-2.0, `cargo-deny` clean) dependencies required across Waves 2–4: `sentinel-core`, `tokio`, `reqwest` (rustls-tls, http2, gzip), `sonic-rs`, `tokio-tungstenite` (rustls-tls-webpki-roots), `ed25519-dalek`, `rsa`, `sha2`, `base64`, `zstd`, `arrow`, `parquet`, `zip`, `csv`, `encoding_rs`, `toml`, `serde`, `jiff`, `tracing`, `thiserror`, `rand`.

### 4.2 Centralized GCRA / Token Bucket Rate Limiter & HTTP Gateway (`src/rate_limit/`, `src/http/`)

- `RateLimiter` supports 4 deterministic concurrency-safe strategies (zero mutex held across `.await`, Rule S2):
  1. `GcraFixedWindow` — exact arrival spacing (e.g., FRED 120 req/min, OpenFIGI 250 req/min, GLEIF 60 req/min).
  2. `ContinuousTokenBucket` — variable per-endpoint token cost (`acquire(cost: u32)`) + exponential backoff with jitter starting from `50 ms` on HTTP 429 (prepared for Kalshi & Brapi).
  3. `SequentialBurstOne` — strict FIFO queue with `burst = 1` and configurable minimum inter-request delay (prepared for USPTO `burst = 1` and Tesouro SICONFI `>= 40 s` spacing).
  4. `LatencyAdaptivePacer` — tracks rolling p95 latency and automatically steps down pacing cadence when upstream latency spikes without HTTP 429 (Cloudflare soft throttling).
- `HttpGateway` wraps a single shared HTTP/2 `reqwest::Client` (rustls), acquires a `RateLimiter` permit before every outbound call, injects redacted auth headers from memory (Rule S5: NEVER logs API keys, query tokens, or `Authorization` headers), and reports latency/status telemetry to `LatencyAdaptivePacer`.

### 4.3 Declarative `provider.toml` Manifest Loader (`src/manifest.rs`)

- Parses and validates every `provider.toml` against `sentinel_core::ProviderManifest` (`id`, `region`, `asset_classes`, `protocols`, `pit_vintages`, `byok_required`, `commercial_redistribution_allowed`, `rate_limit`, `contract_tests`).
- Each connector below MUST ship a valid `provider.toml` inside its subdirectory (automatically discovered by `tools/sentinel_progress.py` scanning `crates/sentinel-providers/**/provider.toml`).

### 4.4 Official Free Connectors (`src/official/`)

All connectors implement `sentinel_core::DataProvider` (TET cycle) and normalize vendor symbols to canonical IDs via `EntityResolver` at the ingestion boundary (Rule D1):

1. **B3 COTAHIST (`src/official/b3_cotahist/` + `provider.toml`):**
   - `protocols = ["PositionalFile"]`, `pit_vintages = false`, `byok_required = false`, `commercial_redistribution_allowed = true`.
   - Zero-allocation streaming parser for B3's fixed-width **245-byte** COTAHIST layout (`TIPREG = "00"` header, `"01"` daily quote, `"99"` trailer): extracts trade date (`YYYYMMDD`), ticker (`CODNEG`), BDI code, raw OHLC (`PREABE`/`PREMAX`/`PREMIN`/`PREULT` ÷ 100.0), and volume (`QUATOT`/`VOLTOT`), emitting pure `RawOhlcvBar` records (Rule D3).
2. **BCB SGS & Olinda OData (`src/official/bcb/` + `provider.toml`):**
   - `protocols = ["Rest"]`, `pit_vintages = true`, `byok_required = false`, `commercial_redistribution_allowed = true`.
   - Ingests Selic, IBC-Br, PTAX, and Focus OData series into `MacroObservation`.
   - **Mandatory Vendor Quirk Guard:** Explicitly flags or filters preliminary in-progress monthly observations from BCB SGS (`is_preliminary = true` when observation period falls in the current unfinished calendar month).
3. **IBGE SIDRA / Agregados v3 (`src/official/ibge/` + `provider.toml`):**
   - `protocols = ["Rest"]`, `pit_vintages = true`, `byok_required = false`, `commercial_redistribution_allowed = true`.
   - Ingests IPCA (e.g., table `7060`), GDP, and release calendar (`servicodados.ibge.gov.br`); parses `AAAAMM` month codes into `jiff::civil::Date` and automatically chunks multi-variable requests to stay strictly beneath IBGE's **100,000 values/call** cap.
4. **FRED & ALFRED (`src/official/fred_alfred/` + `provider.toml`):**
   - `protocols = ["Rest"]`, `pit_vintages = true`, `byok_required = true` (free key), `commercial_redistribution_allowed = true`.
   - Enforces `120 req/min` GCRA limit and up to `100,000 obs/call`.
   - Always transmits ALFRED bitemporal query parameters (`realtime_start`, `realtime_end`, `output_type`) and populates `observation_date`, `known_at`, `realtime_end`, and `vintage_id` faithfully (Rule D3).

### 4.5 Brapi Pro Connector (`src/brapi/` + `provider.toml`)

- `protocols = ["Rest"]`, `pit_vintages = false`, `byok_required = true`, `commercial_redistribution_allowed = true` (production-licensed tier).
- Covers B3 equities, FIIs, Tesouro, debentures, options, and futures via `brapi.dev` API using a BYOK token passed via the crate-local redacted secret wrapper defined in `src/http/` (redacted from URLs/logs, Rule S5 — see Amendment A1).
- Separates **raw** traded OHLCV bars from corporate actions (`dividendsData` -> `CorporateActionEvent` for dividends/JCP/splits) — NEVER persists Brapi adjusted prices as the sole price series (Rule D3).
- Tags intraday 5-minute quotes with `FreshnessBadge::DelayedShort` (`L`) and EOD quotes with `FreshnessBadge::DelayedEod` (`*`) (Rule D5).
- Enforces configurable rate-limit profile respecting Brapi Pro's `500,000 req/month` budget.

---

## 5. Performance & RAM Budget

- **B3 COTAHIST positional parser benchmark (`benches/providers_bench.rs`):** 100,000 fixed-width 245-byte lines parsed in **< 40 ms** median, streaming peak RAM **< 32 MB**.
- **GCRA / Token Bucket permit acquisition:** **< 5 µs** p95 on uncontended hot path; zero locks held across `.await`.
- **JSON parsing (`sonic-rs`) on Brapi / ALFRED fixtures:** **< 10 ms** for 10,000 observations.
- **Anti-regression gate:** Benchmark metrics MUST NOT regress by more than **`+10%`**.

---

## 6. Deterministic Verification Commands

Run every command from the worktree root and record literal outputs in `.sentinel/handoff.json`:

```bash
cargo check --workspace --all-targets
cargo clippy --workspace --all-targets -- -D warnings
cargo test -p sentinel-providers
cargo bench -p sentinel-providers --no-run
cargo deny check
python3 tools/check_deps.py
python3 tools/sentinel_progress.py --local
git checkout -- docs/progress.json docs/history.jsonl docs/progress.html Cargo.lock 2>/dev/null || true
```

---

## 7. Binary Acceptance Criteria

- [ ] `python3 tools/check_deps.py` exits `0` confirming `sentinel-providers` depends ONLY on `sentinel-core` (zero `sentinel-storage`, `sentinel-bquant`, or `tauri` dependencies).
- [ ] `build.rs` and `src/lib.rs` compile cleanly without `src/stream/` or `src/global/` existing, and a unit test verifies `provider.toml` manifests exist and parse cleanly for all 5 connectors (`b3_cotahist`, `bcb`, `ibge`, `fred_alfred`, `brapi`).
- [ ] Deterministic unit tests prove all 4 `RateLimiter` modes (`GcraFixedWindow`, `ContinuousTokenBucket` with variable cost + 429 exponential jitter backoff, `SequentialBurstOne`, and `LatencyAdaptivePacer`).
- [ ] Offline fixture contract tests pass for B3 COTAHIST (exact 245-byte fixed-width parsing into raw OHLCV), BCB SGS (preliminary in-progress month flagging), IBGE SIDRA (`AAAAMM` parsing + >100k value chunking), FRED/ALFRED (bitemporal `realtime_start`/`realtime_end` preservation), and Brapi Pro (raw OHLCV separated from dividends/JCP + freshness badge tagging + token redaction in logs).
- [ ] Zero live external network calls are executed during `cargo test -p sentinel-providers`.
- [ ] `tools/sentinel_progress.py --local` detects all 5 `provider.toml` manifests cleanly (`providers_total >= 5`).
- [ ] All commands in Section 6 exit with code `0` and literal outputs are recorded in `.sentinel/handoff.json`.
- [ ] `git diff --name-only` contains zero files outside Section 2 (`Scope & Ownership Boundary`) and zero files under `src/stream/**` or `src/global/**`.
- [ ] Zero unrelated auto-formatter churn outside lines changed for this Spec.
