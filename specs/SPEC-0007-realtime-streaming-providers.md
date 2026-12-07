# SPEC-0007: Real-Time Streaming Providers (Polymarket, Kalshi, Binance/Hyperliquid Perps, Finnhub WS) & Local Recorder

- **Spec ID:** `SPEC-0007`
- **Status:** `Draft`
- **Execution Wave:** `Wave 3 (Parallel — 2 Agents, after the sequential SPEC-0011 kickoff)`
- **Model Routing (Implementer):** `Claude Opus 5.5 (high effort)` *(alternate: Antigravity Gemini 4 Neon)*
- **Model Routing (Reviewer):** `Claude Opus 5.5 (high effort, clean context, PR diff)` *(alternate: Antigravity Gemini 4 Neon)*
- **Depends On:** `SPEC-0001`, `SPEC-0002`, `SPEC-0004`, `SPEC-0011` *(core stream contracts, §4.0)*; `SPEC-0003` *(read-only reference: `StorageConfig::parquet_root` layout, no code dependency)*
- **Target Subsystem(s):** `crates/sentinel-providers/src/stream`
- **Branch / Worktree Convention:** `feat/spec-0007-realtime-streaming-providers`
- **Architectural References:** `docs/architecture/01-data-architecture-and-sources.md` (§5 perps, §6 prediction markets, §7 item 3 recorder), `docs/architecture/02-engineering-governance-and-ui.md`, `crates/sentinel-providers/AGENTS.md`

> **Amendment A1 (2026-12-07, Architect — Wave 3 pre-flight, audited against `main` @ `c0c818d`):**
> - **Model routing and GitHub process (human owner):** the implementer and the reviewer are Claude Opus 5.5 at high effort (alternate: Antigravity Gemini 4 Neon). Push the branch `feat/spec-0007-realtime-streaming-providers` to GitHub and open a **draft PR** with the first commit. Commit **and push** often. Reviews happen on the PR diff, CI runs on the PR, and the merge goes through the PR after human sign-off.
> - **Hard dependency on SPEC-0011.** The core on `main` cannot express this Spec's data:
>   - `MarketTickPayload` has only `Quote(QuoteSnapshot)` and `BookDelta(OrderBookDelta)`. Both are keyed by `figi: Figi`.
>   - There is no trade, book-snapshot, funding/open-interest or stream-status payload.
>   - `DataHubTopic::PredictionBook(MarketId)` carries no venue.
>   - There is no venue-keyed perp topic.
>   - `parquet_partition_path(root, asset_class, region, year)` produces `asset_class=/region=/year=`, with no venue and no UTC date.
>   - No recorder segment schema is frozen.
>
>   SPEC-0011 adds the exact contracts listed in §4.0. This Spec consumes them and MUST NOT start before SPEC-0011 is merged. If any §4.0 item is missing or differs on `main`, stop and ask for an Architect amendment. Never edit `crates/sentinel-core/**` here.
> - **Who writes Parquet (Rule S1):** the recorder stays in `src/stream/recorder/**`. It writes Parquet itself with `parquet::arrow::ArrowWriter` (ZSTD), using the crate's existing `arrow`/`parquet` 60.2 dependencies, and never imports `sentinel-storage`.
>   - Its root is injected as `RecorderConfig::parquet_root`. This is the same directory as `sentinel_storage::StorageConfig::parquet_root` (`<data_root>/parquet`), passed in by the composition root.
>   - It writes only the `stream_*` datasets (§4.0.4). These are disjoint from storage's `raw_ohlcv`, `macro_pit_vintages`, `corporate_actions` and `extracted_kpis`, and storage never writes them.
>   - The read API is SPEC-0003 A2 item SA-5, requested by SPEC-0014. It is not part of this Spec.
> - **Composition root is out of scope (gap G1).** `apps/desktop/src-tauri` may never link `sentinel-providers` (Rule S1; SPEC-0006 §3). Which process runs the connectors and injects a `DataHubPublisher` is an open human decision. This Spec delivers library code generic over `P: DataHubPublisher` (the trait returns `impl Future`, so it is not `dyn`-compatible), plus an in-crate test publisher.
> - **SPEC-0004 hooks, as actually merged:**
>   - `build.rs` sets `cfg(sentinel_has_stream)` when `src/stream/mod.rs` exists.
>   - `lib.rs` declares `#[cfg(sentinel_has_stream)] pub mod stream;`.
>   - These dependencies are already declared:
>     - `tokio-tungstenite` 0.30 (`connect`, `handshake`, `rustls-tls-native-roots`; the ring provider; never `webpki-roots`);
>     - `futures-util` 0.3 (`std`, `sink`);
>     - `sonic-rs` 0.5;
>     - `reqwest` 0.12 (`rustls-tls-native-roots`, `http2`, `gzip`), reached only through `HttpGateway`;
>     - `rustls` 0.23 (`ring`);
>     - `ed25519-dalek` 3 (default features, with no `pkcs8`/`pem`);
>     - `rsa` 0.10 (`encoding`);
>     - `sha2` 0.11, `base64` 0.23, `zstd` 0.14;
>     - `arrow` 60.2 (no default features) and `parquet` 60.2 (`arrow`, `zstd`);
>     - `jiff` 1.1 (`tzdb-bundle-always`), the only date-time crate.
>     - `rand` 0.10, `zeroize` 1.9, `tracing`, `thiserror` 2.
>   - `tokio` has `rt`, `macros`, `time` and `sync`. `net` only arrives through `tokio-tungstenite`. There is **no `fs` and no `rt-multi-thread`**, so the recorder uses `std::fs` inside `tokio::task::spawn_blocking`.
>   - **SPEC-0004 implemented no WebSocket supervisor and no 30 s silence logic.** This Spec builds both in `ws_supervisor.rs`.
>   - `HttpGateway` is **GET-only** (`HttpGateway::get(&GatewayRequest)`). `Auth` injects a single header, a bearer token or a query parameter.
>   - The limiter API is `RateLimiter::{token_bucket, latency_adaptive, gcra_fixed_window, from_profile, on_throttled, on_success, record_latency}` plus `rate_limit::backoff_with_jitter`. The types `ContinuousTokenBucket` and `LatencyAdaptivePacer` do not exist.
>   - `manifest::BUNDLED` is a fixed 5-entry array in a protected file, so stream manifests register themselves (§4.7).
>   - `ProviderError` is protected, so stream errors use `stream::StreamError` (§4.7).
>   - `benches/` and `Cargo.toml` are protected, so the performance gate is an ignored release-mode test (§5).
> - **Manifest schema corrections:** the core `ProviderManifest` is strict (`deny_unknown_fields`).
>   - Protocols are lowercase: `["rest", "ws"]`.
>   - Asset classes use the canonical codes `"PERP"`, `"PM"`, `"EQ"`.
>   - `region`, `[rate_limit]` and a non-empty `contract_tests` are mandatory.
>   - Polymarket and Kalshi gain `asset_classes = ["PM"]`, which was missing.
>   - Perps are `["PERP"]`. Spot `CC` is not ingested.
> - **Venue facts reconciled with doc 01 §6:**
>   - **Polymarket:** the client sends a literal text `PING` every 10 s, and the `PONG` reply is not a data frame. The Data API base is `https://data-api.polymarket.com/v2`, and `/v1` returns HTTP 410. A REST `/book` resync runs on **every** reconnect, because the channel has no replay. A `/book` 404 on a resolved market means `StreamState::Closed`, with no retry loop.
>   - **Kalshi:** public REST is a keyless GET of `/markets/{ticker}/orderbook` on `RateLimiter::token_bucket(200, 200.0)` at a cost of 10 tokens per call. A 429 carries no `Retry-After`, so it goes through `on_throttled(None)`, which is SPEC-0004's 50 ms jittered ladder; do not re-implement it. Remove the Write bucket, because the Spec is read-only.
>   - **Hyperliquid:** its info API is POST-only and therefore cannot use the GET gateway. Its book snapshots come from the WebSocket `l2Book` channel, where every message is a full snapshot, and from WebSocket `post` info requests. That satisfies the "snapshot resync" rule without REST.
>   - "Whale-level on-chain signals" are descoped (§3).
> - **Freshness semantics:** §4.1. Silence is measured per connection, on venue data frames only. The 30 s constant comes from core (`FreshnessBadge::STREAM_SILENCE_STALE_AFTER`, §4.0.3). Per-topic UI thresholds belong to SPEC-0006 and SPEC-0011.
> - **SPEC-0004 reviewer follow-ups** (token-bucket tolerance, a per-call cap on Retry-After, the FRED `is_visible_as_of` path, 503 with Retry-After) live in `rate_limit/**`, `http/**` and `official/**`. Those are outside this boundary and go to a later providers amendment. Do not touch them here.
>
> **Parallel Worktree Hygiene:** Do NOT commit `Cargo.lock` or `docs/progress.*` inside this Wave 3 branch. No `Cargo.toml` change is authorized, so `Cargo.lock` must stay byte-identical.
>
> **Amendment A2 (2026-12-07, Architect — sync with SPEC-0011 as specified; core and providers re-verified unchanged between `c0c818d` and `dc4fe9e`):** the body is corrected in place.
> - **§4.0 matches SPEC-0011 §4.4 name for name:** `DataHubTopic::asset_class` is a `const fn`, `MarketTickPayload` is `#[non_exhaustive]` (keep a wildcard arm), snapshot levels are strictly ordered, `FundingRate::normalize` fails with `CoreError::InvalidPayload`, and `StreamDataset` also has `ALL` and `arrow_schema()`.
> - **Keepalives (SPEC-0006 §4.2.4 silence clock):** a healthy but quiet stream publishes `Status(StreamState::Live)` keepalives (§4.1), so the desktop watchdog does not flag a quiet market as stale while its connection is live.
> - **Periodic snapshot time:** a periodic local `BookSnapshot` carries the venue event time of the newest data frame received on its connection (§4.1), so the SPEC-0006 delivery-delay age stays truthful for quiet books.
> - **Recorder `snapshot_id`** is defined (§4.6), and deltas with no recorded base snapshot are skipped.
> - Process and CI checks moved out of §7 into a stage-gate list, so every §7 item is verifiable offline.

---

## 1. Goal

Build Sentinel's low-latency WebSocket streaming layer inside `crates/sentinel-providers/src/stream/`, parsing frames with **`sonic-rs`** SIMD JSON. It covers:

- **Polymarket**: CLOB WebSocket, plus the Gamma API and the CLOB REST `/book` for discovery and resync, and **Data API `/v2`** only.
- **Kalshi**: a WebSocket handshake signed with Ed25519 or RSA-PSS, plus keyless public REST.
- **Crypto perpetuals** on **Binance** (USDⓈ-M) and **Hyperliquid**, normalized for tick size, funding rate and lot units.
- **Finnhub Free WS**, with a hard cap of 50 symbols.

It is paired with a lightweight local recorder that writes Zstd-compressed Parquet snapshots and deltas of microstructure and prediction-market books. The recorder uses the frozen core schemas and partitioning (§4.0).

---

## 2. Scope & Ownership Boundary

The implementing agent may create or modify **ONLY** files inside `crates/sentinel-providers/src/stream/**`, in an isolated Git Worktree. This Spec runs in parallel with `SPEC-0006`, which owns `apps/desktop/src-tauri/**` and `apps/desktop/src/ipc/**`, so the two boundaries are disjoint. It plugs into `sentinel-providers` automatically through `SPEC-0004`'s `build.rs` hook (`cfg(sentinel_has_stream)` → `pub mod stream;`) and needs **zero** edits to `Cargo.toml` or `src/lib.rs`.

### Authorized Paths (Closed List)
- `crates/sentinel-providers/src/stream/**`
  - `crates/sentinel-providers/src/stream/mod.rs` *(module root, `STREAM_BUNDLED` manifests, `register_stream_providers`)*
  - `crates/sentinel-providers/src/stream/error.rs` *(`StreamError`)*
  - `crates/sentinel-providers/src/stream/ws_supervisor.rs`
  - `crates/sentinel-providers/src/stream/book.rs` *(integer-tick local order book shared by connectors and replay)*
  - `crates/sentinel-providers/src/stream/polymarket/**` *(including `provider.toml`)*
  - `crates/sentinel-providers/src/stream/kalshi/**` *(including `provider.toml`)*
  - `crates/sentinel-providers/src/stream/perps/**`
    - `normalize.rs`
    - `binance/**`, including `perps/binance/provider.toml`
    - `hyperliquid/**`, including `perps/hyperliquid/provider.toml`
  - `crates/sentinel-providers/src/stream/finnhub/**` *(including `provider.toml`)*
  - `crates/sentinel-providers/src/stream/recorder/**` *(local Zstd/Parquet snapshot+delta recorder and replay)*
  - `crates/sentinel-providers/src/stream/fixtures/**` *(recorded offline JSON/WS fixtures, loaded with `include_str!`/`include_bytes!` from `#[cfg(test)]` code only)*
  - `crates/sentinel-providers/src/stream/perf.rs` *(`#[cfg(test)]` ignored release-mode performance gate, §5)*

All tests are `#[cfg(test)]` unit modules under `src/stream/**`. They are reachable with `cargo test -p sentinel-providers stream::` and may use the crate's dev-dependencies (`tokio` `net`/`io-util`/`test-util`, `tracing-subscriber`, `http`).

### Protected / Read-Only Paths
- `/AGENTS.md`, `/CLAUDE.md`, `crates/sentinel-providers/AGENTS.md`, `crates/*/AGENTS.md`, `apps/desktop/AGENTS.md`
- `crates/sentinel-providers/Cargo.toml`, `crates/sentinel-providers/build.rs`, `crates/sentinel-providers/src/lib.rs`, `crates/sentinel-providers/src/error.rs`, `crates/sentinel-providers/src/manifest.rs`
- `crates/sentinel-providers/src/rate_limit/**`, `crates/sentinel-providers/src/http/**`, `crates/sentinel-providers/src/registry/**`, `crates/sentinel-providers/src/official/**`, `crates/sentinel-providers/src/brapi/**`, `crates/sentinel-providers/src/global/**` *(SPEC-0010)*
- `crates/sentinel-providers/tests/**`, `crates/sentinel-providers/benches/**`
- `Cargo.toml`, `Cargo.lock`, `deny.toml`, `rust-toolchain.toml`
- `crates/sentinel-core/**` *(SPEC-0011 owns every core change)*, `crates/sentinel-storage/**`, `crates/sentinel-squant/**`, `crates/sentinel-llm/**`, `crates/sentinel-extract/**`, `crates/sentinel-mcp/**`, `apps/desktop/**` *(SPEC-0006)*, `tools/**`, `python/**`
- `docs/architecture/**`, `docs/progress.json`, `docs/history.jsonl`, `docs/progress.html`
- `specs/**`, `.sentinel/**`, `.github/**`

> **Parallel Worktree Hygiene:** Do NOT commit `Cargo.lock` or `docs/progress.*` inside this Wave 3 branch. Push to the draft PR often; every review and CI run happens on the PR.

---

## 3. Out of Scope

- Modifying `crates/sentinel-providers/Cargo.toml`, `build.rs`, `src/lib.rs`, `src/error.rs` or `src/manifest.rs`. If a dependency or feature is missing, stop, record it in the handoff `open_risks`, and ask for an Architect amendment.
- Any `crates/sentinel-core/**` change. All core contracts come from `SPEC-0011` (§4.0).
- Importing `sentinel-storage` into `sentinel-providers` (Rule **S1**). The recorder writes Parquet directly (§4.6). The storage-side read API over `stream_*` datasets is SPEC-0003 A2 item SA-5, for SPEC-0014.
- The composition root (gap G1): the process that builds connectors, bridges vault secrets into `SecretString`, and injects the concrete `DataHubPublisher` and `RecorderConfig::parquet_root`.
- The Tauri DataHub broker, freshness watchdog, desktop IPC wiring and per-`TopicPolicy` UI thresholds (`SPEC-0006`).
- Hyperliquid whale/position tracking (per-wallet `clearinghouseState` polling). The only Hyperliquid signals here are the public book, trade and asset-context channels.
- Bybit, OKX, Deribit and dYdX (a later providers Spec).
- Global EOD and filings providers: EODHD, Tiingo, SEC EDGAR, CVM (`SPEC-0010`, Wave 4).
- Order submission or execution routing. Ingestion is strictly read-only, so there are no Kalshi write buckets or signed REST calls.
- An optional QuestDB sink.

---

## 4. Contracts & Types

Every streaming connector MUST meet these rules:

- Parse frames with **`sonic-rs`** into borrowed structs (`#[serde(borrow)] &'a str`) where possible.
- Route every REST discovery and resync call through `SPEC-0004`'s `HttpGateway::get` and a `RateLimiter`.
- Convert raw venue identifiers to the core instrument keys at ingestion (Rule **D1**, §4.0.1). Symbols are resolved once, at subscribe time, into a connector-owned `symbol → (DataHubTopic, InstrumentKey)` map, never per frame.
- Publish through a generic `P: sentinel_core::DataHubPublisher` (Rule **D2**).
- Tag every envelope with an explicit `FreshnessBadge` (Rule **D5**).
- Obey Rules **S2** and **S5**: no `.unwrap()`, `.expect()`, `println!` or `dbg!`, no lock held across `.await`, and no credential, signed header or token-bearing URL in logs, errors or `Debug`.
- Use only `jiff` for time. The capture instant comes from the injectable `sentinel_providers::official::clock::Clock`; tests use `FixedClock`.

### 4.0 Core contracts consumed (delivered by `SPEC-0011`; read-only here)

The names below are binding. All of them are re-exported from `sentinel_core` (`lib.rs`).

#### 4.0.1 Venue-native instrument keys and topics (`sentinel_core::datahub`)

```rust
/// Venue-native symbol: 1..=128 bytes of [A-Za-z0-9._:@/-], case preserved, no whitespace.
pub struct VenueSymbol(String);            // new(..) -> Result<Self, CoreError>, as_str()
/// Canonical key for asset classes with no FIGI coverage (PERP, PM).
/// Display / FromStr: "<venue>:<symbol>" (split at the FIRST ':'; the symbol may contain ':').
pub struct VenueInstrumentKey { pub venue: ProviderId, pub symbol: VenueSymbol }
pub enum InstrumentKey { Figi(Figi), Venue(VenueInstrumentKey) }

pub enum DataHubTopic {
    // unchanged: MarketQuote(Figi), MarketBook(Figi), MarketTrade(Figi), MacroPit(SeriesId),
    //            NewsStream(NewsChannel), ProviderHealth(ProviderId)
    PredictionBook(VenueInstrumentKey),   // "prediction:book:<venue>:<symbol>"  (was MarketId)
    PredictionTrade(VenueInstrumentKey),  // "prediction:trade:<venue>:<symbol>"
    PerpBook(VenueInstrumentKey),         // "perp:book:<venue>:<symbol>"
    PerpTrade(VenueInstrumentKey),        // "perp:trade:<venue>:<symbol>"  (liquidations included)
    PerpStats(VenueInstrumentKey),        // "perp:stats:<venue>:<symbol>"  (mark/index/OI/funding)
}
impl DataHubTopic { pub const fn asset_class(&self) -> Option<AssetClass> } // Perp* -> PERP, Prediction* -> PM, else None
```

The `market:*` topics still accept only a FIGI. The `perp:*` and `prediction:*` topics accept only a venue key. Symbol conventions:

| Venue (`ProviderId`) | `VenueSymbol` | Example topic |
|---|---|---|
| `polymarket` | CLOB outcome token id (`asset_id`, decimal string) | `prediction:book:polymarket:7132…` |
| `kalshi` | market ticker. The book is the YES contract: bids = YES bids, asks = `1 − NO bids`. | `prediction:book:kalshi:KXFED-25DEC-T4.25` |
| `binance` | USDⓈ-M symbol | `perp:book:binance:BTCUSDT`, `perp:trade:binance:1000PEPEUSDT` |
| `hyperliquid` | perp coin name (HIP-3 names keep their `dex:` prefix) | `perp:stats:hyperliquid:kPEPE` |
| `finnhub` | — (FIGI topics only) | `market:trade:BBG000B9XRY4` |

#### 4.0.2 Payloads (`sentinel_core::datahub`)

```rust
pub struct BookLevel { pub price: f64, pub size: f64 }
pub struct OrderBookSnapshot {
    pub instrument: InstrumentKey,
    pub timestamp_ns: i64,          // venue event time, UTC ns
    pub sequence: u64,              // venue sequence (0 when the venue has none)
    pub bids: Vec<BookLevel>,       // best first (strictly descending price)
    pub asks: Vec<BookLevel>,       // best first (strictly ascending price)
}
// CHANGED: `figi: Figi` -> `instrument: InstrumentKey`; other fields unchanged (size == 0.0 removes).
pub struct OrderBookDelta { pub instrument: InstrumentKey, pub timestamp_ns: i64, pub sequence: u64,
                            pub side: BookSide, pub price: f64, pub size: f64 }
pub enum TradeSide { Buy, Sell, Unknown }   // aggressor side
pub struct TradeTick {
    pub instrument: InstrumentKey, pub timestamp_ns: i64,
    pub price: f64,                 // per base unit (perps) / probability 0..=1 (PM) / per share (EQ)
    pub size: f64,                  // base-asset units (perps) / contracts (PM) / shares (EQ)
    pub aggressor: TradeSide, pub is_liquidation: bool, pub trade_id: Option<String>,
}
pub struct FundingRate { pub raw_rate: f64, pub interval_secs: u32, pub rate_8h: f64, pub apr: f64,
                         pub next_funding_ns: Option<i64> }
impl FundingRate {
    /// rate_8h = raw * 28_800 / interval_secs ; apr = raw * 31_536_000 / interval_secs (simple, 365 d).
    /// `CoreError::InvalidPayload` on interval_secs == 0 or a non-finite raw_rate.
    pub fn normalize(raw_rate: f64, interval_secs: u32, next_funding_ns: Option<i64>) -> Result<Self, CoreError>;
}
pub struct PerpStatsUpdate { pub instrument: VenueInstrumentKey, pub timestamp_ns: i64,
    pub mark_price: Option<f64>, pub index_price: Option<f64>,
    pub open_interest_base: Option<f64>, pub funding: Option<FundingRate> }
pub enum StreamState { Live, Stale, Resyncing, Closed }
pub struct StreamStatusUpdate { pub instrument: InstrumentKey, pub state: StreamState, pub silent_for_ms: u64 }

#[non_exhaustive]                       // keep a wildcard arm in every match
pub enum MarketTickPayload {
    Quote(QuoteSnapshot),               // unchanged (FIGI-keyed)
    BookDelta(OrderBookDelta),
    BookSnapshot(OrderBookSnapshot),
    Trade(TradeTick),
    PerpStats(PerpStatsUpdate),
    Status(StreamStatusUpdate),
}
impl MarketTickEnvelope {
    /// The topic family must match the payload kind, and the topic key must equal the payload instrument
    /// (`CoreError::InvalidTopic`); finite values, non-negative sizes, ordered snapshots and PM prices in
    /// 0..=1 (`CoreError::InvalidPayload`). Full table: SPEC-0011 §4.4.3.
    pub fn validate(&self) -> Result<(), CoreError>;
}
```

`MarketTickEnvelope::sequence` is stamped **by the producer** per `(source_provider, topic)`. It is strictly increasing and never reset by a reconnect or resync. `received_at_ns` is the local capture instant from the injected `Clock`. The venue event time lives in the payload's `timestamp_ns`.

#### 4.0.3 Freshness constant (`sentinel_core::freshness`)

`FreshnessBadge::STREAM_SILENCE_STALE_AFTER: Duration = 30 s`. The SPEC-0006 watchdog and this Spec's supervisor share it. `FreshnessBadge::from_age` (`Live` < 60 s, `DelayedShort` ≤ 20 min) is unchanged and is not used on stream envelopes.

#### 4.0.4 Recorder partitioning and segment schemas (`sentinel_core::datahub`)

```rust
pub enum StreamDataset { BookSnapshots, BookDeltas, Trades, PerpStats }
impl StreamDataset { pub const ALL: [Self; 4]; pub const fn dir_name(self) -> &'static str; pub fn arrow_schema(self) -> Schema }
//  "stream_book_snapshots" | "stream_book_deltas" | "stream_trades" | "stream_perp_stats"
/// <parquet_root>/<dataset>/asset_class=<CODE>/venue=<provider_id>/date=<YYYY-MM-DD>  (UTC date)
pub fn stream_partition_path(parquet_root: &Path, dataset: StreamDataset, asset_class: AssetClass,
                             venue: &ProviderId, utc_date: jiff::civil::Date) -> PathBuf;
```

The existing `parquet_partition_path` (`asset_class=/region=/year=`) is unchanged, and storage keeps using it. The recorder MUST NOT use it.

The segment schemas below are frozen. Every time column is `Int64` UTC nanoseconds. `instrument_key` is `Utf8`, written as `InstrumentKey` `Display` (always the `<venue>:<symbol>` form here, because only PERP and PM are recorded). No column is nullable unless marked `?`.

| Function | Columns |
|---|---|
| `stream_book_snapshot_arrow_schema()` | `instrument_key`, `timestamp_ns`, `received_at_ns`, `snapshot_id: UInt64`, `sequence: UInt64`, `side: UInt8` (0 bid, 1 ask), `level: UInt16` (0 = best), `price: Float64`, `size: Float64` |
| `stream_book_delta_arrow_schema()` | `instrument_key`, `timestamp_ns`, `received_at_ns`, `snapshot_id: UInt64` (base snapshot), `sequence: UInt64`, `side: UInt8`, `price: Float64`, `size: Float64` (0 removes) |
| `stream_trade_arrow_schema()` | `instrument_key`, `timestamp_ns`, `received_at_ns`, `price: Float64`, `size: Float64`, `aggressor: UInt8` (0 buy, 1 sell, 2 unknown), `is_liquidation: Boolean`, `trade_id: Utf8?` |
| `stream_perp_stats_arrow_schema()` | `instrument_key`, `timestamp_ns`, `received_at_ns`, `mark_price: Float64?`, `index_price: Float64?`, `open_interest_base: Float64?`, `funding_raw_rate: Float64?`, `funding_interval_secs: UInt32?`, `funding_rate_8h: Float64?`, `funding_apr: Float64?`, `next_funding_ns: Int64?` |

`received_at_ns` is the first-capture instant, the stream analogue of `known_at`. Readers filter `received_at_ns <= as_of` (Rule D3 spirit).

### 4.1 Resilient WebSocket Supervisor (`src/stream/ws_supervisor.rs`)

- It runs over `tokio-tungstenite` 0.30. Production URLs are `wss://` with the crate's rustls **ring** provider and **native roots**: use `connect_async` or `connect_async_tls_with_config(.., connector = None)` and never build a `webpki-roots` config. Tests use plaintext `ws://127.0.0.1:<port>` loopback servers (`tokio_tungstenite::accept_async`).
- Set a `WebSocketConfig` with explicit bounds: `max_message_size` ≤ 16 MiB and `max_frame_size` ≤ 4 MiB.
- Read and write go through `futures_util::{StreamExt, SinkExt}` split halves. Writes are serialized through one bounded `tokio::sync::mpsc` writer task, so no lock is held across `.await`.
- **Heartbeats, per venue.** Venue replies are **not** data frames.

  | Venue | Heartbeat | Notes |
  |---|---|---|
  | Polymarket | text `PING` every **10 s**, expects `PONG` | — |
  | Hyperliquid | `{"method":"ping"}` every **20 s** | the server closes the connection after 60 s with no client message |
  | Kalshi, Binance, Finnhub | answer server ping frames with pongs | tungstenite's auto-pong must be flushed by the writer task |
  | Binance | proactive reconnect after **23 h 50 m** | sessions are capped at 24 h |

- **Reconnect:** wait `rate_limit::backoff_with_jitter(attempt, rand::random())`, starting at 50 ms and capped at 30 s. `attempt` resets once a session has stayed `Live` for ≥ 60 s.
- **>30 s silence staleness rule** (`crates/sentinel-providers/AGENTS.md` §3). Silence is measured **per connection** with `tokio::time::Instant`, over parsed venue **data** frames only; heartbeats, pongs and subscription acknowledgements do not count. When a connection exceeds `FreshnessBadge::STREAM_SILENCE_STALE_AFTER`:
  1. Publish `MarketTickPayload::Status(StreamStatusUpdate { state: Stale, silent_for_ms, .. })` with `freshness: FreshnessBadge::Stale` on every topic the connection carries.
  2. Drop the connection, then reconnect with backoff and resubscribe.
  3. Publish `Status(Resyncing)` and buffer incoming deltas. The buffer is bounded; on overflow, restart the resync.
  4. Fetch the venue snapshot (§4.2–§4.5).
  5. Apply the buffered deltas whose sequence is after the snapshot. Drop older ones. A sequence gap triggers another resync.
  6. Publish `BookSnapshot` with `freshness: Live`, then resume publishing deltas as `Live`.

  The same resync path runs on **every** reconnect, whatever its cause. Deltas are never applied to an unsynced book.
- **Freshness on stream envelopes:** `Live` (`A`) while the connection is synced. `Stale` (`S`/`STALE`) from the moment silence is detected until the resynced snapshot is published. `Status(Closed)` (with `freshness: Stale`) for a resolved or expired market. `DelayedShort` and `DelayedEod` are never used here.
- **Keepalives (A2):** while a connection is synced and its data silence is ≤ `STREAM_SILENCE_STALE_AFTER`, every topic it carries that has published nothing for **10 s** receives one `Status(StreamStatusUpdate { state: Live, silent_for_ms: <connection data silence in ms>, .. })` with `freshness: Live`, at most one per topic per 10 s. Keepalives take the next `sequence` of their topic like any envelope, are never recorded (§4.6), and stop as soon as the connection goes `Stale`. The SPEC-0006 watchdog counts them as receipts for its silence clock.
- Connectors publish a periodic `BookSnapshot` from their local book every **60 s** (configurable), plus one after every resync. Subscribers and the recorder can therefore rebuild state without venue REST calls. A resync snapshot carries the venue snapshot's own event time. A periodic local snapshot carries, as `timestamp_ns`, the venue event time of the newest data frame received on its connection: one connection delivers frames in order, so the book is known-complete up to that instant.
- **Local book (`src/stream/book.rs`):**
  - It stores price levels as **integer ticks** (`i64`) in `BTreeMap`s. A price must map to the tick grid within `1e-9` relative error, otherwise the frame is rejected as `StreamError::OffTick` and counted. Prices are never rounded and sub-tick levels are never fabricated.
  - `size == 0.0` removes a level.

### 4.2 Polymarket Connector (`src/stream/polymarket/` + `provider.toml`)

- **Manifest:**
  ```toml
  id = "polymarket"
  region = "GLOBAL"
  asset_classes = ["PM"]
  protocols = ["rest", "ws"]
  pit_vintages = false
  byok_required = false
  commercial_redistribution_allowed = true
  contract_tests = ["src/stream/polymarket/mod.rs"]

  [rate_limit]
  kind = "latency_adaptive"
  requests = 1500
  per_seconds = 10
  ```
  This is the CLOB `/book` budget. The Gamma `/markets` limit (300/10 s) and the Data API limit (800/10 s) use separate `RateLimiter::latency_adaptive(interval, Duration::from_secs(2))` gateways, built from named constants in this module.
- **Surfaces.** Base URLs live in a `PolymarketEndpoints` struct with production constants, and tests override them with loopback URLs:
  - Gamma (`https://gamma-api.polymarket.com`): discovery.
  - CLOB REST (`https://clob.polymarket.com/book?token_id=<id>`): snapshot resync.
  - CLOB market WebSocket (`wss://ws-subscriptions-clob.polymarket.com/ws/market`). Verify the host against the vendor docs at implementation time; the recorded fixtures are authoritative for tests. Its subscribe message is `{"assets_ids":[…],"type":"market","custom_feature_enabled":true}`.
  - Data API v2 (`https://data-api.polymarket.com/v2`).
- **Event mapping:**

  | Polymarket event | Published as |
  |---|---|
  | `book` | `BookSnapshot` |
  | `price_change` | `BookDelta` |
  | `last_trade_price` | `Trade` on `prediction:trade:polymarket:<token>` |
  | `tick_size_change` | updates the tick grid |
  | `best_bid_ask` | top-of-book refresh; no publish when unchanged |
  | `market_resolved` | `Status(Closed)` and unsubscribe |

  Prices are probabilities in `[0, 1]`.
- **Mandatory quirk guards:**
  - Every Data API path is built by one function whose prefix is the `/v2` base. A unit test asserts that no constructed URL contains `/v1/` or ends in `/v1`.
  - Both `version=v2` markets (`positionIds`) and legacy markets (`clobTokenIds`) resolve to the same CLOB token-id `VenueSymbol`.
  - REST latencies feed `RateLimiter::record_latency` through the gateway, so the latency-adaptive pacer self-throttles before Cloudflare's silent degradation.
  - A REST `/book` resync runs on **every** reconnect and after any `> 30 s` silence. An HTTP 404 on `/book` means the market is resolved: publish `Status(Closed)` and never retry it.

### 4.3 Kalshi Connector (`src/stream/kalshi/` + `provider.toml`)

- **Manifest:** `id = "kalshi"`, `region = "US"`, `asset_classes = ["PM"]`, `protocols = ["rest", "ws"]`, `pit_vintages = false`, `byok_required = true` (required for the WebSocket; public REST reads are keyless), `commercial_redistribution_allowed = true`, `contract_tests = ["src/stream/kalshi/mod.rs"]`, `[rate_limit] kind = "token_bucket"`, `requests = 200`, `per_seconds = 1`, `burst = 200` (Basic tier, 200 read tokens/s).
- **REST:** `https://external-api.kalshi.com/trade-api/v2` (doc 01; it is a constant in `KalshiEndpoints`, so verify the host at implementation time). The orderbook snapshot is a keyless GET of `/markets/{ticker}/orderbook` with `GatewayRequest::with_cost(10)`. HTTP 429 carries no `Retry-After`. The gateway's existing `on_throttled(None)` path applies SPEC-0004's exponential backoff with jitter from **50 ms**; do not re-implement it.
- **WebSocket:** `wss://external-api-ws.kalshi.com/trade-api/ws/v2`. The handshake request is built through `tokio_tungstenite::tungstenite::client::IntoClientRequest` and carries three headers: `KALSHI-ACCESS-KEY`, `KALSHI-ACCESS-TIMESTAMP` (Unix ms) and `KALSHI-ACCESS-SIGNATURE`. The signature is base64 over `timestamp_ms + "GET" + "/trade-api/ws/v2"`.
  - **Ed25519 (default):** `ed25519_dalek::SigningKey`. The crate's `pkcs8` feature is off, so take the 32-byte seed from the PKCS#8 `OneAsymmetricKey` DER (OID `1.3.101.112`) after PEM armor removal and `base64` decode.
  - **RSA-PSS:** `rsa::pss::BlindedSigningKey::<sha2::Sha256>` with salt length = digest length and `rand::rng()`. Keys load with `rsa::pkcs8::DecodePrivateKey::from_pkcs8_pem`. PKCS#1 (`BEGIN RSA PRIVATE KEY`) loads with `rsa::pkcs1::DecodeRsaPrivateKey::from_pkcs1_der` after armor removal.
  - Credentials arrive as `KalshiCredentials { key_id: SecretString, private_key_pem: SecretString, algorithm: KalshiKeyAlgorithm }`, where `KalshiKeyAlgorithm::{Ed25519, RsaPss}` defaults to `Ed25519`. The `Debug` of the credentials and of the built request prints `[REDACTED]`. Key material and signatures are never logged.
- **Channels:** `orderbook_delta` gives a snapshot plus deltas with `seq`; a gap triggers a resync. `trade` is published on `prediction:trade:kalshi:<ticker>`. Cent prices map to probabilities with `/ 100`. The resync snapshot is the REST orderbook (Rule §4.1); the WebSocket `orderbook_snapshot` is accepted only as the base for subsequent deltas when its `seq` is not older than the REST snapshot.

### 4.4 Crypto Perpetuals Connectors: Binance & Hyperliquid (`src/stream/perps/`)

- **Manifests:** `perps/binance/provider.toml` and `perps/hyperliquid/provider.toml`.
  - Common fields: `region = "GLOBAL"`, `asset_classes = ["PERP"]`, `protocols = ["rest", "ws"]` (Hyperliquid: `["ws"]`, see below), `pit_vintages = false`, `byok_required = false`, `commercial_redistribution_allowed = true` *(see the licensing risk in the handoff)*.
  - Binance: `[rate_limit] kind = "fixed_window"`, `requests = 2400`, `per_seconds = 60` (request weight). Each REST call uses `with_cost(weight)`: depth with `limit=1000` costs 20, `exchangeInfo` 1, `fundingInfo` 1, `openInterest` 1.
  - Hyperliquid: `[rate_limit] kind = "fixed_window"`, `requests = 1200`, `per_seconds = 60`. Its budget applies to WebSocket `post` requests through a `RateLimiter` used directly.
- **Binance USDⓈ-M:**
  - Endpoints: `wss://fstream.binance.com/stream?streams=…` and `https://fapi.binance.com`.
  - Streams map as follows: `<sym>@depth@100ms` → `BookDelta`; `<sym>@aggTrade` → `Trade`; `<sym>@markPrice@1s` → `PerpStats` (mark, index, funding rate, next funding time); `!forceOrder@arr` → `Trade { is_liquidation: true }`.
  - Order-book sync follows Binance's documented algorithm:
    1. Buffer the WebSocket events.
    2. Fetch `GET /fapi/v1/depth?limit=1000`.
    3. Drop events with `u < lastUpdateId`.
    4. The first applied event must satisfy `U <= lastUpdateId + 1 <= u`.
    5. Every following event must have `pu == previous u`. Any break triggers a resync.
  - Tick size comes from `exchangeInfo` `PRICE_FILTER.tickSize`. The funding interval comes from `GET /fapi/v1/fundingInfo` `fundingIntervalHours`, and is 8 h when absent. Open interest comes from `GET /fapi/v1/openInterest`, polled at most every 30 s per subscribed symbol.
- **Hyperliquid:**
  - Endpoint: `wss://api.hyperliquid.xyz/ws`.
  - Channels map as follows: `l2Book` → `BookSnapshot`, since every message is a full snapshot and that *is* the resync; `trades` → `Trade`; `activeAssetCtx` → `PerpStats` (`markPx`, `oraclePx` as the index, `openInterest` in base units, `funding` as the hourly rate).
  - Metadata (`meta`: `szDecimals`, asset names) is fetched with the WebSocket `{"method":"post","id":…,"request":{"type":"info","payload":{"type":"meta"}}}`. The info API is POST-only and `HttpGateway` is GET-only, so Hyperliquid makes **no REST calls** and its manifest declares `protocols = ["ws"]`.
- **Mandatory microstructure normalizer (`src/stream/perps/normalize.rs`):**
  1. **Exact venue tick size:**
     - `TickRule::Fixed { tick: f64 }` (Binance).
     - `TickRule::HyperliquidSigFigs { sz_decimals: u8 }`: at most 5 significant figures, integer prices exempt, and at most `6 − sz_decimals` decimals.
     - `TickRule::tick_at(price) -> f64` must give `1.00` at BTC `78,000` on Hyperliquid and `0.10` on Binance BTCUSDT.
     - No quote is ever rounded or fabricated (see `book.rs`).
  2. **Funding:** store the raw rate and the original interval (Binance 8 h or 4 h, Hyperliquid 1 h), and build the canonical values with `sentinel_core::FundingRate::normalize`. Example: Hyperliquid hourly `0.0000125` gives `rate_8h = 0.0001` and `apr = 0.1095`, the same as Binance 8 h `0.0001`.
  3. **Contract and lot units:** `LotMultiplier::from_symbol(venue, symbol) -> u64` reads the deterministic prefixes `1000000`, `100000`, `10000`, `1000`, `1M` and `k` (Hyperliquid, lowercase `k` followed by an uppercase letter). It feeds `price_per_coin = price / m` and `size_base = qty * m`. Examples: `1000PEPEUSDT` → 1,000, `kPEPE` → 1,000, `1MBABYDOGEUSDT` → 1,000,000. The `VenueSymbol` keeps the native ticker. Each segment's Parquet key-value metadata records the multiplier and tick rule (`sentinel.lot_multiplier`, `sentinel.tick_rule`).

### 4.5 Finnhub Free WebSocket Connector (`src/stream/finnhub/` + `provider.toml`)

- **Manifest:** `id = "finnhub"`, `region = "US"`, `asset_classes = ["EQ"]`, `protocols = ["rest", "ws"]`, `pit_vintages = false`, `byok_required = true`, `commercial_redistribution_allowed = false` *(personal/non-commercial BYOK isolation, `crates/sentinel-providers/AGENTS.md` §4)*, `contract_tests = ["src/stream/finnhub/mod.rs"]`, `[rate_limit] kind = "fixed_window"`, `requests = 60`, `per_seconds = 60`, `burst = 30`.
- **Subscription cap:** a hard limit of **50 simultaneous symbols**, counted as unique symbols per connector instance and checked **before** any network I/O. Exceeding it returns `StreamError::SubscriptionLimitExceeded { max: 50, requested }`.
- **Token handling:** the token travels in the WebSocket URL (`wss://ws.finnhub.io?token=…`). One function builds that URL from a `SecretString`. Logs carry the host only. A `tracing-subscriber` capture test asserts that the token never appears.
- **Trade frames** (`{"type":"trade","data":[{s,p,v,t,c}]}`) become `TradeTick { instrument: InstrumentKey::Figi(..), aggressor: Unknown, .. }` on `market:trade:<FIGI>`, published `Live` (`A`).
  - Symbols resolve once, at subscribe time, through `EntityResolver::resolve_vendor_ticker(&ProviderId::new("finnhub")?, symbol)`. An unresolved symbol fails the subscription with `ProviderError::Unresolved`.
  - No quote is fabricated, because the free WebSocket carries trades only.

### 4.6 Local Microstructure & Prediction-Market Recorder (`src/stream/recorder/`)

- **API:**
  ```rust
  pub struct RecorderConfig {
      pub parquet_root: PathBuf,            // = StorageConfig::parquet_root, injected by the composition root
      pub channel_capacity: usize,          // default 16_384
      pub max_buffered_bytes: usize,        // default 32 MiB (hard RAM ceiling incl. open row groups)
      pub max_rows_per_segment: usize,      // default 250_000
      pub max_segment_age: Duration,        // default 60 s
      pub zstd_level: i32,                  // default 3
  }
  pub struct RecorderHandle { /* bounded mpsc sender + join handle */ }
  impl RecorderHandle {
      pub fn spawn(cfg: RecorderConfig) -> Result<Self, StreamError>;
      pub async fn shutdown(self) -> Result<RecorderStats, StreamError>; // flushes and commits open segments
  }
  pub struct RecorderStats { pub rows_written: u64, pub segments_committed: u64, pub dropped_events: u64 }
  /// Tee: forwards to `inner` and records recordable payloads (one envelope clone per recorded event).
  pub struct RecordingPublisher<P> { /* inner: P, recorder: RecorderHandle */ }
  impl<P: DataHubPublisher + Sync> DataHubPublisher for RecordingPublisher<P> { /* … */ }
  pub fn reconstruct_book_from_segments(segments: &[PathBuf], instrument: &InstrumentKey, at_ns: i64)
      -> Result<OrderBookSnapshot, StreamError>;
  ```
- **What is recorded:** topics whose `DataHubTopic::asset_class()` is `PERP` or `PM`.

  | Payload | Dataset |
  |---|---|
  | `BookSnapshot` | `StreamDataset::BookSnapshots` |
  | `BookDelta` | `BookDeltas` |
  | `Trade` | `Trades` |
  | `PerpStats` | `PerpStats` |

  `Status` and `Quote` are not recorded. Finnhub (EQ, non-commercial) is **never** recorded. The partition is `sentinel_core::stream_partition_path(root, dataset, asset_class, &envelope.source_provider, utc_date(received_at_ns))`, where `utc_date` uses `jiff`.
- **`snapshot_id`:** a snapshot row's `snapshot_id` is its envelope's `received_at_ns` as `u64` (unique per instrument and increasing across recorder restarts). Every delta row carries the `snapshot_id` of the latest recorded snapshot of its instrument. A delta whose instrument has no recorded snapshot yet in this recorder session is skipped and counted in a `tracing` counter (not in `dropped_events`); the next periodic snapshot (≤ 60 s) starts the chain.
- **Non-blocking I/O:** events flow through a bounded `tokio::sync::mpsc` channel. A single writer task performs all file I/O inside `tokio::task::spawn_blocking`, with `std::fs` and `parquet::arrow::ArrowWriter`. `WriterProperties` set `Compression::ZSTD(ZstdLevel::try_new(zstd_level)?)` and the key-value metadata `sentinel.schema_version = "1"`, `sentinel.venue` and `sentinel.tick_rule`. `RecordingPublisher` uses `try_send`. When the channel is full it increments `dropped_events` and logs a warning, but it **never** blocks the WebSocket read loop.
- **Atomic segment rotation:**
  - Write `seg-<first_received_ns:020>-<writer_seq:06>.parquet.tmp` in the partition directory.
  - Then `File::sync_all`, then `std::fs::rename` to `.parquet`, then a best-effort fsync of the parent directory on Unix.
  - Rotate on `max_rows_per_segment`, `max_segment_age`, a change of UTC date (partition) or shutdown.
  - At startup, sweep and delete orphan `*.parquet.tmp` files.
- **Replay:** `reconstruct_book_from_segments` reads the segments in name order with `parquet::arrow::arrow_reader::ParquetRecordBatchReaderBuilder`. It takes the latest snapshot with `received_at_ns <= at_ns` and applies the deltas with the same `snapshot_id` and `received_at_ns <= at_ns`. This preserves historical order books that Polymarket discards after resolution.

### 4.7 Module root, manifests and errors (`src/stream/mod.rs`, `src/stream/error.rs`)

- `pub const STREAM_BUNDLED: [(&str, &str); 5]` lists `("polymarket", …)`, `("kalshi", …)`, `("binance", …)`, `("hyperliquid", …)` and `("finnhub", …)`, each loaded with `include_str!`.
- `pub fn register_stream_providers(registry: &mut ProviderRegistry) -> Result<(), ProviderError>` registers them through `ProviderRegistry::register`. Do not edit `manifest::BUNDLED`; the composition root calls both `ProviderRegistry::bundled()` and this function.
- The SPEC-0019 dashboard generator (`tools/sentinel_progress.py` → `tools/dashboard/legacy.py::scan_providers`) finds the five `provider.toml` files automatically, because it walks `crates/sentinel-providers/**` for `provider.toml` and groups `src/stream/**` as `stream`. No `tools/**` edit is needed.
- **`StreamError` (`thiserror`):**
  - `SubscriptionLimitExceeded { max: usize, requested: usize }`
  - `Protocol { venue: &'static str, reason: String }`
  - `SequenceGap { venue: &'static str, expected: u64, got: u64 }`
  - `OffTick { venue: &'static str }`
  - `Signing(String)`, which never contains key material
  - `Recorder(String)`
  - `Io(#[from] std::io::Error)`
  - `Closed`
  - `Provider(#[from] ProviderError)`
  - `Core(#[from] CoreError)`

  `impl From<StreamError> for ProviderError` maps:
  - `SubscriptionLimitExceeded` to `Unsupported`;
  - `Protocol`, `SequenceGap` and `OffTick` to `Parse` (with the `ProviderError::parse(..)` helper);
  - `Signing` to `InvalidConfig`;
  - `Io`, `Recorder` and `Closed` to `Transport`;
  - `Provider` and `Core` to their inner error (`Core` becomes `ProviderError::Core`).
- The test-only `CapturingPublisher` (`#[cfg(test)]`) implements `DataHubPublisher` over a `std::sync::Mutex<Vec<MarketTickEnvelope>>`. It is never locked across an `.await`, and every published envelope passes `MarketTickEnvelope::validate()`.

---

## 5. Performance & RAM Budget

- **`sonic-rs` frame parse plus microstructure normalization:** **≥ 50,000 frames/s** per core and **< 20 µs** p95 per frame. It is measured on recorded Polymarket, Binance and Hyperliquid fixtures (≥ 10,000 frames each) by `stream::perf::frame_parse_p95_under_20us`, an `#[ignore]` test run in release mode (see §6; there is no Criterion bench, because `benches/` and `Cargo.toml` are protected). Hot paths avoid unnecessary `.clone()`. The only permitted clone is the recorder tee's single envelope copy.
- **Local Zstd/Parquet recorder:**
  - Its bounded buffer, open row groups included, stays **≤ 32 MiB RAM** (`max_buffered_bytes`).
  - **Zero dropped events** (`RecorderStats::dropped_events == 0`) under a **2,000 msgs/s** synthetic burst sustained for 10 s.
  - Zstd compression ratio **≥ 3.0×** on the L2 delta fixture. The ratio is `Σ column_chunk.uncompressed_size / Σ column_chunk.compressed_size` from the Parquet footer (`ParquetMetaData`), so it is deterministic.
- **Offline determinism:** 100% of unit and contract tests run offline, against loopback WebSocket servers, `ScriptedTransport`/loopback HTTP and recorded fixtures, with `tokio::time::pause` for heartbeat and silence timing. CI makes zero live network calls.

---

## 6. Deterministic Verification Commands

Run every command from the worktree root and record the literal outputs in `.sentinel/handoff.json` (schema `.sentinel/handoff-template.json`; a worktree-local file that is never committed):

```bash
cargo check --workspace --all-targets
cargo clippy --workspace --all-targets -- -D warnings
cargo test -p sentinel-providers stream::
cargo test --release -p sentinel-providers stream::perf -- --ignored
cargo test --workspace
cargo deny check
python3 tools/check_deps.py --self-test
python3 tools/check_deps.py
python3 tools/sentinel_progress.py --local
git diff --exit-code -- Cargo.lock
git checkout -- docs/progress.json docs/history.jsonl docs/progress.html 2>/dev/null || true
git diff --name-only origin/main...HEAD
git diff -w --name-only origin/main...HEAD
```

---

## 7. Binary Acceptance Criteria

- [ ] `crates/sentinel-providers/src/stream/mod.rs` compiles through `SPEC-0004`'s `build.rs` hook with **zero** changes to `Cargo.toml`, `build.rs`, `src/lib.rs`, `src/error.rs` or `src/manifest.rs`, and the existing `tests/wiring.rs` still passes.
- [ ] Every type in §4.0 is consumed from `sentinel_core` as delivered by SPEC-0011. No core type is re-declared locally, and every envelope published in the tests passes `MarketTickEnvelope::validate()`.
- [ ] `python3 tools/check_deps.py` exits `0`, proving that `sentinel-providers` has zero dependency on `sentinel-storage`, `sentinel-squant`, `sentinel-llm`, `sentinel-extract`, `sentinel-mcp` or `tauri`.
- [ ] All 5 streaming `provider.toml` manifests (`polymarket`, `kalshi`, `binance`, `hyperliquid`, `finnhub`) parse through `ProviderManifest::from_toml_str` and register through `register_stream_providers`. They use lowercase protocols and canonical asset-class codes, and `finnhub` declares `commercial_redistribution_allowed = false`.
- [ ] Offline loopback WebSocket/HTTP contract tests verify:
  - **Supervisor:** under paused time, `> 30 s` without data frames (heartbeat replies excluded) publishes `Status(Stale)` with `FreshnessBadge::Stale` on every affected topic. It then reconnects with jittered backoff from 50 ms, resyncs and publishes a `Live` `BookSnapshot`. No delta is applied before the snapshot, and `MarketTickEnvelope::sequence` keeps increasing across reconnects. On a synced connection whose instrument is quiet for 25 s while other instruments keep the connection busy, the quiet instrument's topics receive exactly one `Status(Live)` keepalive per 10 s, and a periodic snapshot's `timestamp_ns` equals the newest venue event time on that connection.
  - **Polymarket:** sends a text `PING` every `10 s`, subscribes with `custom_feature_enabled: true`, rejects any `/v1` Data API path, runs a REST `/book` resync after a simulated disconnect and after `> 30 s` silence, and turns a `/book` 404 into `Status(Closed)` with no retry.
  - **Kalshi:** builds valid Ed25519 (default) and RSA-PSS signed handshake headers (signatures verified with the public keys in the test), and applies `on_throttled(None)` backoff from `50 ms` on HTTP 429 with no `Retry-After`. Secrets never appear in `Debug` output or logs.
  - **Perps normalizer:** keeps Hyperliquid's 5-significant-figure tick (`1.00` at BTC `78,000`, versus `0.10` on Binance), rejects off-tick prices, turns `1 h`/`8 h` funding into the exact `rate_8h` and `apr`, and normalizes `1000PEPEUSDT`, `kPEPE` and `1MBABYDOGEUSDT` to base units. Binance depth sync rejects a `pu` break and resyncs.
  - **Finnhub:** enforces the hard 50-symbol cap before any I/O, and never logs the BYOK token (checked by a captured `tracing` output test).
- [ ] The recorder test writes snapshot, delta, trade and perp-stats segments under `stream_partition_path(..)`, each with a schema equal to `StreamDataset::arrow_schema()` (§4.0.4). It verifies the atomic `.tmp` → `.parquet` rotation and the orphan sweep, a compression ratio ≥ 3.0, a peak of the recorder's byte accounting ≤ `max_buffered_bytes` (32 MiB) and `dropped_events == 0` at 2,000 msgs/s sustained for 10 s. `reconstruct_book_from_segments` reproduces the exact L2 state, every delta row's `snapshot_id` equals the `received_at_ns` of its base snapshot, and a delta received before any snapshot is not written.
- [ ] `stream::perf::frame_parse_p95_under_20us` passes in release mode. Production code has zero `.unwrap()`, `.expect()`, `println!` or `dbg!`, and holds no lock across `.await`.
- [ ] Every command in Section 6 exits with code `0`, and the literal outputs are recorded in `.sentinel/handoff.json`.
- [ ] `git diff --name-only origin/main...HEAD` lists **ONLY** files under `crates/sentinel-providers/src/stream/**`, and `Cargo.lock` is unchanged.
- [ ] `git diff -w --name-only origin/main...HEAD` lists exactly the same files as `git diff --name-only origin/main...HEAD`, so no file is changed by whitespace or formatting only.

**Stage-gate process checks** (verified online by the Architect and the human owner; not implementer acceptance criteria): the work is pushed on `feat/spec-0007-realtime-streaming-providers` with a draft PR open from the first commit, PR CI is green before review, and the review was done on the PR diff by a clean-context reviewer.
