# SPEC-0007: Real-Time Streaming Providers (Polymarket, Kalshi, Binance/Hyperliquid Perps, Finnhub WS) & Local Recorder

- **Spec ID:** `SPEC-0007`
- **Status:** `Draft`
- **Execution Wave:** `Wave 3 (Parallel — 2 Agents, after the sequential SPEC-0011 kickoff)`
- **Model Routing (Implementer):** `Claude Opus 5.5 (high effort)` *(alternate: Antigravity Gemini 4 Neon)*
- **Model Routing (Reviewer):** `Claude Opus 5.5 (high effort, clean context, PR diff)` *(alternate: Antigravity Gemini 4 Neon)*
- **Depends On:** `SPEC-0001`, `SPEC-0002`, `SPEC-0004`, `SPEC-0011` *(core stream contracts, §4.0)*; `SPEC-0003` *(read-only reference: `StorageConfig::parquet_root` layout, no code dependency)*
- **Target Subsystem(s):** `crates/sentinel-providers/src/stream`
- **Branch / Worktree Convention:** `feat/spec-0007-realtime-streaming-providers`
- **Architectural References:** `docs/architecture/01-data-architecture-and-sources.md` (§5 perps, §6 prediction markets, §7 item 3 recorder), `docs/architecture/02-engineering-governance-and-ui.md`, `crates/sentinel-providers/AGENTS.md`, `docs/research/2026-12-07-personalbb-port-audit.md` (P-17, A3)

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
>   - It writes only the `stream_*` datasets (§4.0.4), plus its `_stream_recorder/` control directory (A3, §4.6.3). These are disjoint from storage's `raw_ohlcv`, `macro_pit_vintages`, `corporate_actions` and `extracted_kpis`, and storage never writes them.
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
>
> **Amendment A3 (2026-12-07, Architect — PersonalBB port, audit item P-17 of `docs/research/2026-12-07-personalbb-port-audit.md`):** the recorder gains the durability model of the owner's earlier PersonalBB `tsstore` collector, rewritten for Rust, Parquet zstd and stream data. The body is corrected in place (§1, §3, §4.6, §4.7, §5, §7). The boundary is unchanged: everything lives in `src/stream/recorder/**` and `src/stream/error.rs`. No core name changes, and no `Cargo.toml` change (`sha2`, `serde`, `sonic-rs`, `jiff`, `parquet` are already declared).
> - **Sealed, immutable partitions with SHA-256 (§4.6.5).** A UTC-date partition is sealed `seal_grace` after its day ends. Sealing writes `_v0001.manifest.json`, which lists every segment with its SHA-256. A sealed manifest and the segments it lists are never modified.
> - **A new version on late correction (§4.6.5).** A row for a sealed day goes into a new segment. The next manifest version lists the old segments plus the new one, and records the SHA-256 of the version it supersedes. Versions share segment files, so a superseded version costs no data bytes. This replaces PersonalBB's full-copy versions and its 7-day `SUPERSEDED_KEEP` rule.
> - **Coverage and gap ledger (§4.6.6).** Coverage is derived from evidence: a `Live` envelope vouches for at most `STREAM_SILENCE_STALE_AFTER`. Expectation comes from watch spans, not session calendars. Each gap has a closed `GapReason`. A gap is never estimated or filled with data. When later data covers it, the gap is marked `filled_at_ns` and stays in the ledger. New API: `RecorderHandle::{watch, unwatch, flush, stats}`.
> - **Crash-safe journal (§4.6.4).** Every segment commit goes through a journal: intent → rename → ledger. `RecorderHandle::spawn` (now `async`) takes an OS file lock and runs recovery before it accepts any event. Coverage is never claimed for rows that are not on disk.
> - **OHLCV roll-up rules (§4.6.8).** A pure `recorder/rollup.rs` builds bars from trades and rolls bars up. `n` counts non-empty 60 s base buckets, and empty buckets are never invented. Persisting bars needs a core dataset that does not exist yet (cross-spec need X1). Until X1 lands, `stream_trades` is never dropped.
> - **Disk byte budget and retention (§4.6.7).** Retention drops sealed partitions by age per dataset. When the store is over budget it trims to 90 % of the budget, dropping the oldest `book_deltas`, then `book_snapshots`, then `perp_stats`. Each drop leaves a `_dropped.json` tombstone. If the store is still over budget, recording pauses and the paused span becomes an `over_budget` gap.
> - **Provenance and licence.** This design is rewritten from the owner's own PersonalBB code (`tsstore.py`, `docs/tsstore.md`, `test_tsstore.py`). No AGPL/FinceptTerminal source is involved, and no PersonalBB data or Yahoo-sourced test rows are ported. All recorder fixtures and vectors are synthetic. Not ported: csv.gz, SQLite catalogue, capture scheduling, session calendars and the PL-2 mirror (§3).
> - **Cross-spec needs (not edited here):**
>   - **X1:** SPEC-0011 A2 (the Wave 4 pre-flight follow-up, Architect-routed) adds `StreamDataset::TradeBars` (`stream_trade_bars`) with a frozen schema matching `TradeBar`, so trades can be rolled up before they are dropped. *Superseded by SPEC-0011 A2: `TradeBars` is deferred (§4.8.1 and §4.8.8 item 6).*
>   - **X2:** SPEC-0003 SA-5 reads the recorder only through the §4.6.3 ledger rules. If the manifest structs are needed outside providers, they move to core.
>   - **X3:** storage never creates `stream_*` or `_stream_recorder` under `parquet_root`.
>   - **X4:** the G1 composition root calls `watch`/`unwatch`.
> - **Owner decisions (defaults below; changing a default is a config change, not a re-spec):** a disk budget of 8 GiB; `book_deltas` kept 7 days and `book_snapshots` 30 days; `trades` and `perp_stats` never age-dropped; recording paused while over budget; and a clean shutdown does **not** close watch spans, so app-closed time is recorded as `collector_off` gaps.
> - **Critic pass (2026-12-07).** X1 is named as part of SPEC-0011 A2 (the Wave 4 pre-flight follow-up) instead of an unnamed follow-up. `providers.toml` policy rows for the stream ids are pre-created by SPEC-0028 M1 as `implemented = false` and flipped by SPEC-0028; this Spec never edits `providers.toml` (SPEC-0028 X-07b). Recorder fixtures stay synthetic. The closed boundary is unchanged.
>
> **Amendment A4 (2026-12-08, Architect — issue #29 review follow-up; owner decisions of the issue #27/#29/#30 triage; audited against `main` @ `0db16d7`):** the body is corrected in place (§4.1, §4.2, §4.4, §4.6.2, §4.6.4, §5, §7); this block lists every change and why. Code comments and the two behaviour changes (A4.4, A4.5) ship in the issue #29 follow-up code PR, inside `src/stream/**`; that PR also carries fixes that need no spec text (r1 Kalshi cent-range rejection and checked sequence arithmetic, r2 a 30 s `CONNECT_TIMEOUT`, r8 the recovery rename guard, r19 sampled parse-error logging). The boundary is unchanged. Notes N1 and N2 stay open for an owner or Architect decision.
> - **A4.1 — Binance first-event rule (§4.4 order-book sync, step 4; issue #29 items r3 and r13).** The body said `U <= lastUpdateId + 1 <= u`. The code applies the first event when `U <= lastUpdateId + 1` **and** `u >= lastUpdateId` (`ws_supervisor.rs:1074-1077`; `SeqRule::Binance` doc at `:254-256`; `perps/binance/mod.rs:10-12`). That is the Binance USDⓈ-M rule ("the first processed event should have `U <= lastUpdateId` AND `u >= lastUpdateId`"), widened by one on `U`. *§4.4 step 4 is corrected in place.* An event with `u == lastUpdateId` is applied instead of forcing a resync. That is harmless: level sizes are absolute, so re-applying it is idempotent. No code change.
> - **A4.2 — Polymarket `best_bid_ask` (§4.2 event table; issue #29 items r4 and r21).** The body said "top-of-book refresh; no publish when unchanged", which does not say what happens when the top changed. The code compares it with the local book, counts `top_of_book_mismatches`, logs at `debug`, and never publishes or resyncs (`polymarket/mod.rs:476-483`, module doc at `:10`; `ws_supervisor.rs:1233-1243`). *The §4.2 row is corrected in place.* Reason: `book` and `price_change` are authoritative for L2, publishing a synthetic top of book would invent levels with unknown sizes (the §4.1 "never fabricate" rule), and no topic or payload exists for it.
> - **A4.3 — Freshness is per topic (§4.1 "Freshness on stream envelopes"; issue #29 item r5).** The body said `Live` "while the connection is synced". *The §4.1 freshness bullet is corrected in place (and the keepalive bullet now names the book-only sync condition).* This is the code: `ws_supervisor.rs:1203-1224` publishes trades and stats `Live`; `begin_session` (`:801-815`) publishes `Resyncing` on every slot; housekeeping gates keepalives with `slot != Slot::Book || book_synced` (`:1304`). Trades and stats depend on no book state, and coupling them to the book would add `source_error` gaps to `stream_trades` and `stream_perp_stats` during every resync (`recorder/writer.rs:195`). The code PR adds a comment at the keepalive gate.
> - **A4.4 — A timer flush drains the channel first; the in-flight window is not vouched for (§4.6.4 step 1 and the coverage claim rule; issue #29 item r7).** Today the writer's `run()` loop (`recorder/mod.rs:402-430`) runs a timer flush without draining the channel, and `Writer::flush_tick` claims `clock.now()` (`writer.rs:926-927`). Envelopes still queued in the channel can therefore fall inside the claimed span, which contradicts "the ledger never vouches for rows not on disk". *§4.6.4 step 1 is corrected in place, as implemented by the code PR.* *The coverage claim rule gains the in-flight residual in place.*
> - **A4.5 — A local snapshot after a rejected `BookDelta` (§4.1 periodic snapshot bullet; issue #29 item r9, issue #32 option 3b, issue #27 item c8).** Today `Supervisor::flush_out` only counts a publish error and logs it (`ws_supervisor.rs:1383-1391`), so after the SPEC-0006 broker rejects a delta with "resync required, send a book snapshot" (`apps/desktop/src-tauri/src/datahub/broker.rs:630-643`), subscribers stay on `S` until the next periodic snapshot (≤ 60 s). *The §4.1 periodic-snapshot bullet is extended in place.* The 1 s floor throttles a closed hub, which rejects everything. A supervisor publishes straight into the SPEC-0006 broker only in tests and benches (S1 keeps vendor producers out of the desktop process; live feeds run in the SPEC-0026 host), so in production A4.5 reacts only to rejections its own sink returns. A broker-forced resync on the desktop reaches a producer behind SPEC-0026 only through Amendment A5 below (the snapshot-now handle).
> - **A4.6 — Perf gate fixtures (§5 first bullet; issue #29 item r11).** The body said "recorded … fixtures (≥ 10,000 frames each)". The gate cycles the recorded fixture lines (7 Polymarket, 9 Binance and 9 Hyperliquid lines) to `FRAMES_PER_VENUE = 10_000` measured frames after a warm-up, and times `adapter.parse` plus normalization (`stream/perf.rs:1-4`, `:26`, `:79-112`). *§5 is corrected in place.* Larger recorded fixtures are not required, because CI is offline. Gating `StreamCore::on_events` or book application would be a new §5 amendment, not this amendment. No code change.
> - **A4.7 — `sentinel.tick_rule` is a per-venue descriptor (§4.4 normalizer item 3 and §4.6.2; issue #29 item r14).** The recorder writes a per-venue rule descriptor, for example `fixed:exchangeInfo.PRICE_FILTER.tickSize`, `hyperliquid_sig_figs:5:sz_decimals=meta`, `fixed:tick_size_change` or `fixed:0.01` (`recorder/writer.rs:267-278`). It is not the instrument's tick size or `szDecimals`. *§4.4 normalizer item 3 and §4.6.2 are corrected in place.* Reasons: the recorder sees normalized envelopes only, and a Polymarket tick can change inside one segment (`tick_size_change`). Replay works on `f64` prices and reads no tick. The code PR extends the `tick_rule_of` doc comment.
> - **A4.8 — The reconnect attempt resets after 60 s of connection, not of `Live` (§4.1 "Reconnect"; issue #29 item r16).** `attempt` resets when a session lived ≥ `ATTEMPT_RESET_AFTER` (60 s), measured from connect (`ws_supervisor.rs:62-63`, `:1457-1460`, `:1500`). *§4.1 "Reconnect" is corrected in place.* "Live" is per instrument on a multi-instrument connection, so "the session stayed `Live`" has no single meaning. The only difference: a session that keeps receiving data frames but never syncs (its snapshot fetches fail and are retried on the same connection, `:1605-1615`) also resets the backoff after 60 s. At worst that is one 50 ms reconnect per session of 60 s or more. A silent session ends at 30 s and never resets. The code PR extends the `ATTEMPT_RESET_AFTER` doc comment.
> - **A4.9 — Keepalive acceptance window (§7 Supervisor criterion; issue #29 item r20).** The criterion says the quiet instrument is quiet "for 25 s". Its test, `quiet_instrument_gets_one_keepalive_per_10s_and_periodic_snapshot_time` (`ws_supervisor.rs:2089`), keeps the other instrument busy for 65 s and asserts 6 keepalives per quiet topic. Since keepalives are capped at one per topic per 10 s, that is exactly one per 10 s. *The §7 Supervisor criterion is corrected in place.* No code change.
> - **A4.10 — Loopback transport in tests (§4.1 first bullet; issue #29 item r15).** The supervisor and venue contract tests use an in-memory duplex transport under paused time (`DuplexConnector`, `ws_supervisor.rs:1707-1714`). One test drives the production connector over a real TCP loopback (`polymarket/mod.rs:910`, `real_tcp_loopback_session_with_the_production_connector`). *The §4.1 first bullet is corrected in place.* No code change.
> - **Architect notes (decided by the owner on 2026-12-09: N1 takes option A plus C, N2 takes option (a); see Amendment A7 and §8 Q1 and Q2).**
>   - **N1 — Recorder losses and `snapshot_id` chaining (§4.6.2, §4.6.6, §4.6.9; issue #29 item r6).** `Writer::ingest` sets the instrument's `snapshot_id` only after the over-budget and dropped-partition returns (`writer.rs:794-797`, `:805-809`, `:815-816`). A snapshot lost there, or lost to a full channel in `RecorderHandle::record` (`recorder/mod.rs:285-290`, the tee's `try_send`, which writes only an all-instrument `recorder_dropped` mark, `writer.rs:693-712`), keeps the old id, and later deltas carry it (`writer.rs:852`). `reconstruct_book_from_segments` reads segments only, never the ledger, so it applies post-loss deltas to the pre-loss base and can return a mis-chained, possibly crossed book. This follows §4.6.2 literally. Coverage is protected, because loss spans are subtracted at seal (`ledger.rs:715-739`); replay is not. Options:
>     - (A) After any recorder loss, clear `snapshot_id` (for every instrument on a channel drop, because that mark is global). Later deltas are skipped, and a `no_base_snapshot`-style mark runs until the next recorded snapshot. Replay then returns the stale pre-loss book. This needs the §4.6.6 `no_base_snapshot` row widened beyond "watch start to first snapshot".
>     - (B) Keep the writer, and amend §4.6.9 and SPEC-0003 SA-5 so replay takes the ledger or partition and refuses to rebuild across a `recorder_dropped`, `over_budget` or `no_base_snapshot` gap. This changes the frozen replay API (SA-5, SPEC-0011 A2).
>     - (C) Documentation only: readers consult the gaps before trusting `reconstruct_book_from_segments`.
>
>     *Recommendation:* A plus C, or B if the owner accepts the SA-5 API change. A alone turns a mis-chained book into a stale but consistent one; only B prevents a silent wrong answer. *Until decided:* C. The code PR adds the caveat as a doc comment near the `snapshot_id` chaining.
>   - **N2 — An empty book cannot be represented in `stream_book_snapshots` (§4.0.4, §4.6.9; issue #29 item r12; question for SPEC-0011 / SPEC-0003 SA-5).** The frozen schema is one row per level (`crates/sentinel-core/src/datahub.rs:1141-1155`), so an empty `BookSnapshot`, for example a Polymarket book near resolution, writes no rows. `reconstruct_book_from_segments` takes the newest id from snapshot rows or delta `snapshot_id`s (`recorder/segment.rs:641-643`). If no delta follows the empty snapshot, replay falls back to the older non-empty snapshot and rebuilds a stale book (`:653-661`). Live data is not affected. Options: (a) a marker row inside the frozen columns (for example `level = u16::MAX`, `size = 0.0`) that replay and SA-5 readers treat as "book is empty", which needs an SA-5 reader convention; (b) a SPEC-0011 schema amendment (an explicit marker, or segment key-value metadata listing empty snapshot ids); (c) accept and document. *Recommendation:* (a) if SA-5 can adopt the marker convention, otherwise (c). *Until decided:* (c). The code PR extends the `segment.rs:588-594` doc comment to the no-following-delta case.
>
> **Amendment A5 (2026-12-08, Architect — snapshot-now handle; issue #32 option 1(a); owner sign-off of Proposed Amendment PA-1 on 2026-12-08; cross-reference to SPEC-0006 Amendment A6, which owns the evidence, the decision and the rejected options; body text synced with the code on `feat/spec-0007-a5-snapshot-now` @ `43d64ee`):** the body is corrected in place (§4.1, §7); this block lists every change and why. The code is on `feat/spec-0007-a5-snapshot-now` (commits `2ffdda2` and `43d64ee`) and touches only `src/stream/ws_supervisor.rs`; the boundary is unchanged.
> - **Numbering.** `PA-1` was a provisional proposed-amendment label shared with SPEC-0006 and SPEC-0026. At sign-off it took the next free number of each Spec: A5 here, A6 in SPEC-0006 and A1 in SPEC-0026.
> - **Entry point (§4.1, new "Snapshot-now handle" bullet).** `Supervisor::snapshot_requests()` (and `StreamCore::snapshot_requests()`) returns a cheap, clonable `SnapshotRequests` handle, taken before `run_until`. `request_instrument(&InstrumentKey)` and `request_topic(&DataHubTopic)` set the instrument's pending flag and return `true`; a request that names no book instrument of the supervisor returns `false` and is counted. Housekeeping (every 250 ms) turns a pending flag on a synced book into the same "snapshot due" flag as A4.5, so a `BookSnapshot` from the local book, with the same timestamp and sequence derivation as the periodic snapshot, is published once at least 1 s (`REJECTED_DELTA_SNAPSHOT_MIN`) has passed since that instrument's last snapshot of any kind. Requests inside the window coalesce into that one snapshot. A request on an unsynced book is dropped, because its resync snapshot answers it, and any published `BookSnapshot` of the instrument clears a pending request.
> - **Never REST.** A requested snapshot never calls `fetch_snapshot`, so it never goes through the SPEC-0028 gateway, breaker or admission (SPEC-0028 X-07a). It cannot cause venue load, whatever the request rate.
> - **Callers.** The SPEC-0026 host routes `datahub.request_snapshot` and its own ingest-overflow requests here through `request_topic` (SPEC-0026 A1). A test or bench composition (the only in-process kind, per S1) drains the SPEC-0006 A6 broker accessor (`take_base_requests`) and calls the handle directly.
> - **Code sync (2026-12-08): where the code differs from the PA-1 wording.** The body describes the code; the PA-1 text said otherwise here:
>   - *Where the handle comes from.* PA-1: "each venue `supervisor()` builder also returns a … handle". The builders are unchanged and still return `Result<Supervisor<..>, StreamError>`; the handle comes from `Supervisor::snapshot_requests()` on that supervisor, called before `run_until` consumes it. This keeps every builder signature stable.
>   - *Unsynced book.* PA-1: an unsynced instrument "skips" the request. The code drops it and does not defer it. A pending flag is cleared when housekeeping takes it while the book is unsynced or inactive, by `start_resync` (which includes every session start), and by any published `BookSnapshot` of the instrument (resync base, synced venue snapshot, periodic, rejected-delta or requested), because that snapshot answers it.
>   - *Unknown instrument or topic.* PA-1 did not say. The code ignores it: `false` plus `SupervisorStats::snapshot_requests_ignored`, with no typed error, matching the SPEC-0026 A1 "ignored and counted" rule. Matching requests are counted in `SupervisorStats::snapshot_requests`.
>   - *Rate limit.* The 1 s window reuses `REJECTED_DELTA_SNAPSHOT_MIN` rather than a new constant, because A4.5 and A5 share one "snapshot due" flag and one rate limit. Its doc now covers both uses.
>   - *Timing.* A request is honoured at the next 250 ms housekeeping tick (`HOUSEKEEPING_TICK`), not immediately.
> - **Optional backstop (option 3a): not taken up at sign-off.** The default `PERIODIC_SNAPSHOT_EVERY` stays 60 s, and the venue builders gain no `SupervisorConfig` parameter. A host-set backstop of about 30 s stays possible as a later amendment; no default changes.
> - **Tests (§7 Supervisor criterion, new "Snapshot-now handle" item).** PA-1 asked for one supervisor test (one local-book snapshot within one housekeeping tick after the rate-limit window, no `fetch_snapshot` call, a second request inside the window coalesced, nothing for an unsynced instrument). The code covers that in `snapshot_request_publishes_one_local_snapshot_per_window_without_rest`, and adds `snapshot_request_on_an_unsynced_book_is_dropped_not_deferred` and `a_snapshot_published_between_ticks_answers_a_pending_request` for the clearing rules above.
>
> **Amendment A6 (2026-12-09, Architect — the recorder refuses venue `kalshi`; owner decision on issue #45 (2026-12-09), "never store Kalshi data; load it on demand only"; cross-reference to SPEC-0036 Amendment A1, rules R1–R5; audited against `main` @ `77ae12d`):** the body is corrected in place (§4.6.1, §4.6.2, §4.6.4, §7); this block lists every change and why. The boundary of the code PR is the closed list in A6.6. It is narrower than §2.
> - **Numbering.** A1–A5 are taken; A5 is the signed-off PA-1 snapshot-now handle. No Spec, no `docs/ledger.json` entry and no open branch names a SPEC-0007 A6, so this is A6.
> - **A6.1 — Why.** The §4.6 recorder is venue-generic. It records every `PERP`/`PM` topic, so a host that tees a Kalshi supervisor through `RecordingPublisher`, or calls `watch` on a Kalshi topic, would write `venue=kalshi` segments, ledgers and manifests under `parquet_root`. The `tick_rule_of` table even names Kalshi (`"kalshi" => "fixed:0.01"`, `recorder/writer.rs:291`). The owner decided on issue #45 that Kalshi data is never stored. The basis is the Kalshi Developer Agreement v1.1 §3 and §3.1, which forbid "collecting, caching, aggregating, or storing" the data. SPEC-0036 A1 makes the data on demand and memory only (R1). R2 forbids every storage sink, a recorder segment included, and forbids any log or telemetry field carrying a Kalshi value. SPEC-0036 A1 names this refusal a SPEC-0007 follow-up. A6 is that follow-up. The Kalshi connector itself (§4.3) is unchanged: it still streams live data to the DataHub for on-demand display (SPEC-0036 A1 R4).
> - **A6.2 — The rule.** The recorder refuses venue `kalshi` unconditionally, at every entry point that could create a segment, a file or a ledger entry. It never writes a Kalshi segment (`.tmp` or `.parquet`), partition directory, `_open.json`, manifest, tombstone, journal entry, `state.json` watch span, coverage entry or gap. It keeps no Kalshi row in its in-memory buffers or instrument state. No configuration, flag or host option turns this off. An envelope is a Kalshi envelope when its topic's `VenueInstrumentKey::venue` **or** its `source_provider` is `kalshi`. Both count, because `MarketTickEnvelope::validate` does not tie the two together and the partition path uses `source_provider` (§4.6.2). The venue string is `crate::stream::kalshi::VENUE`, which is read-only here, so the recorder's write paths carry no `"kalshi"` literal.
> - **A6.3 — The typed error.** `StreamError` is not extended. §4.7 lists its variants and its `ProviderError` mapping, and a refusal is a recorder failure. The refusal is the existing `StreamError::Recorder` variant. Its message is a new public constant, `pub const KALSHI_NEVER_RECORDED: &str = "venue kalshi is never recorded (owner decision #45)"`, in `stream::recorder`. A caller matches it with `StreamError::Recorder(m) if m.starts_with(KALSHI_NEVER_RECORDED)`, and it maps to `ProviderError::Transport` like every `Recorder` error. Every refusal's message equals the constant, except the recovery refusal of a pending journal, which appends `": pending journal <journal path relative to parquet_root>"` (item 6). Neither the error nor any log line carries a Kalshi instrument key, symbol, price or size (SPEC-0036 A1 R2); a journal path carries none. A refusal logs at most one `debug` line, with no field derived from the envelope. The venue match ignores ASCII case, because venues read back from disk (partition paths, `state.json`, journals) are not validated as `ProviderId`s.
> - **A6.4 — Entry points (refuse as early as possible, then again defensively).**
>   1. **Enable: `RecorderHandle::watch` and `RecorderHandle::unwatch`.** A Kalshi topic returns `Err(StreamError::Recorder(KALSHI_NEVER_RECORDED))` before any command is queued. `unwatch` refuses too, so a Kalshi topic gets the same answer from every handle method.
>   2. **Record: `RecordingPublisher::publish` (the tee).** A Kalshi envelope is never copied. It is still forwarded to `inner` unchanged, and `inner`'s result is returned, so live display is unaffected. `publish` returns the inner `CoreError`, so it cannot return the refusal, and failing the publish would break on-demand display. The refusal is not a loss: `dropped_events` does not move, and no `recorder_dropped` mark is written.
>   3. **`RecorderHandle::record` (crate-internal).** Defensive: a Kalshi envelope is discarded before `try_send`, with the same no-loss rule as item 2.
>   4. **Writer: `Writer::watch` and `Writer::ingest`.** Defensive: a Kalshi key or envelope returns before any state change. That means no instrument entry, no watch span, no evidence, no mark, no `last_recv` and no `note_drops`. `ingest` returns `Ok(())`, not an error, because an error there stops the writer for every other venue (`run_batch`).
>   5. **Segment open: `PartKey::dir`.** Every partition file the writer creates is placed through `PartKey::dir`: the segment `.tmp` and `.parquet` (`commit`, before `create_dir_all`), `_open.json` (journal apply, downtime marks), manifests (seal and late versions) and `_dropped.json`. It returns the A6.3 error for venue `kalshi`, so a Kalshi row that somehow reaches a commit fails closed before any directory or file exists.
>   6. **Recovery (`RecorderHandle::spawn`).** A watch span is a Kalshi span when its `venue` **or** the venue of its `instrument_key` is `kalshi`.
>      - **`state.json`.** Kalshi spans restored from `state.json` are dropped first, before journal replay. If any was dropped, `state.json` is rewritten atomically at once, so it no longer holds them.
>      - **Journals.** Before a journal is applied, Kalshi spans are dropped from its `state`, so the `state.json` that the apply writes never holds one. A journal that names a `kalshi` partition, in a segment or a ledger delta, makes `spawn` fail with the A6.3 error plus the journal's relative path. That happens before any file is touched: no rename, no apply, no `*.tmp` removal.
>      - **Leftover partitions.** The partition scan skips `venue=kalshi` directories, so they are never sealed, versioned, counted in `bytes_on_disk` or written. Like every `*.tmp` under `stream_*`, their `*.tmp` files are deleted by recovery step 2. Deleting leftover temporary data fits decision #45. Their other files are not touched.
>      - **One warning.** When the scan skipped any, `spawn` emits exactly one `tracing::warn!`. It carries only the count, as the field `partitions`, and the fixed remediation message `"<n> partitions of a never-recorded venue under parquet_root; delete them (#45)"`. There is no venue, key or path in it.
>      - **No purge.** Leftover partitions are never deleted automatically. Deleting them is an owner action. In practice no root holds Kalshi data: no composition root has run the recorder yet (gap G1), and the tests use temporary roots.
> - **A6.5 — Tick rule and tests.**
>   - The `"kalshi" => "fixed:0.01"` arm of `tick_rule_of` is removed. The A4.7 list of example descriptors is historical. A venue the table does not name falls to `venue_native`, and Kalshi never reaches the table.
>   - Existing tests that record Kalshi switch to Polymarket. Only `a_buffered_ws_snapshot_after_the_rest_base_replays_to_the_ws_book` (`recorder/tests.rs`) records Kalshi. It drives `StreamCore` with a `kalshi` key and `CoreVenue { venue: "kalshi", .. }`, and it moves to a `polymarket` key and venue. Polymarket also resyncs from REST (`rest_resync: true`, §4.2), so the REST-base-then-buffered-WS-snapshot ordering it proves is unchanged. The test helper that classifies `kalshi` keys as `PM` may stay, because the refusal tests need Kalshi `Prediction*` topics, and a helper records nothing.
>   - New tests (in `recorder/tests.rs`) prove the refusal at each A6.4 entry point, and prove that zero bytes reach disk (§7 A6 criterion). Each guard is observable on its own: a test fails when only that guard is removed.
> - **Review round 1 (2026-12-09, clean-context review of the code PR).** These items are corrected in place above (A6.3, A6.4 item 6) and in §4.6.1, §4.6.4 and §7.
>   - F1: journal replay could write a Kalshi span back into `state.json`, and a dropped span stayed in `state.json` until the next commit.
>   - F2: leftover partitions were skipped silently; they now get one count-only warning.
>   - F3: the `record` guard gets its own test, on a closed channel.
>   - N1: the venue match ignores case.
>   - N2: the `*.tmp` wording is corrected.
>   - N3: the §4.6.1 order is fixed.
>   - N4: spans are also matched by `instrument_key`.
>   - N5: the journal refusal names the journal.
>
>   Kalshi values reaching logs through the DataHub broker, `CoreError::InvalidTopic` or `ws_supervisor.rs` are outside this amendment. They are tracked on issue #45 as a SPEC-0006/SPEC-0007 follow-up (F4).
> - **A6.6 — Closed boundary of the code PR** (`fix/spec-0007-recorder-refuses-kalshi`, stacked on this docs PR). Only these files may change:
>   - `crates/sentinel-providers/src/stream/recorder/mod.rs`: `KALSHI_NEVER_RECORDED` and its re-export, the venue predicate use in `watch`, `unwatch`, the tee and `record` (A6.4 items 1–3).
>   - `crates/sentinel-providers/src/stream/recorder/writer.rs`: the venue predicate, the `Writer::watch`/`ingest` guards, and the recovery rules of item 6: the span filters with the `state.json` rewrite, the journal check, the partition-scan skip and the count-only warning. It also removes the tick-rule arm (A6.5).
>   - `crates/sentinel-providers/src/stream/recorder/ledger.rs`: the `PartKey::dir` guard (item 5).
>   - `crates/sentinel-providers/src/stream/recorder/tests.rs`: the switched test and the new tests (A6.5).
>
>   `ws_supervisor.rs` is **not** in the boundary. The supervisor never enables recording: the recorder's only entry points are `RecorderHandle` and `RecordingPublisher`, and no code outside `recorder/**` calls them. `error.rs` is not in the boundary either (A6.3), nor are `kalshi/**` (read only, for `VENUE`), `segment.rs` and `rollup.rs`. `Cargo.toml` and `Cargo.lock` are unchanged.
> - **Cross-spec notes (not edited here).** SPEC-0026 (the host) may tee every supervisor, Kalshi included, through `RecordingPublisher`. The recorder refuses Kalshi itself, so the host needs no filter for correctness. A host that calls `watch` on a Kalshi topic gets the A6.3 error and should not treat it as fatal. SPEC-0036 A1 needs no change, because it already names this follow-up.
>
> **Amendment A7 (2026-12-09, Architect — book-chain breaks on recorder loss, and the empty-book marker row; owner decisions on §8 Q1 and Q2, 2026-12-09: "go with the recommendations"; closes Amendment A4 notes N1 and N2; audited against `main` @ `ee25f34`):** the body is corrected in place (§4.0.4, §4.6.2, §4.6.6, §4.6.9, §7), and §8 Q1 and Q2 are marked decided; this block lists every change and why. The code ships in `fix/spec-0007-a7-recorder-loss-empty-book`; its closed boundary is A7.4.
> - **Numbering.** A1–A6 are taken (A6 is the Kalshi refusal), so this is A7.
> - **Decisions.** Q1 (N1) takes option **A plus C**. B was recommended only if the owner accepted a change to the frozen SA-5 replay API, which the decision does not include. Q2 (N2) takes option **(a)**, because its condition holds: SA-5 is not implemented yet (no storage code reads `stream_*`), and the §4.6.3 read rule and §4.6.9 are already binding on it, so it adopts the marker from its first line of code.
> - **A7.1 — A recorder loss breaks the book chain (§4.6.2 `snapshot_id`, §4.6.6; Q1, option A).**
>   - *Breaks.* An instrument's chain breaks when the recorder loses one of its book rows:
>     - (i) `dropped_events` increased (a full channel). The loss is placed in channel order (A7.6 item 1): every instrument breaks at the first envelope queued **after** the drop, and envelopes queued before it, a snapshot included, are processed on the unbroken chain. The break time is the start of the `recorder_dropped` mark, the highest `received_at_ns` processed before that envelope.
>     - (ii) A `BookSnapshot` or `BookDelta` envelope of the instrument is discarded over budget, at the highest `received_at_ns` processed so far, the discarded envelope included (A7.6 item 2).
>     - (iii) A `BookSnapshot` or `BookDelta` envelope of the instrument is discarded for a dropped partition (late), at the highest `received_at_ns` processed so far, the discarded envelope included (A7.6 item 2).
>   - *Not breaks.* These do not break a chain: an envelope refused for venue `kalshi` (A6), a late row written into a sealed partition (it is on disk), a delta skipped for lack of a base, and a lost `Trade`, `PerpStats`, `Status` or `Quote`.
>   - *What a break does.* Only an instrument whose chain is running (it has a recorded `snapshot_id`) is affected:
>     - Its `snapshot_id` is cleared.
>     - Its deltas are skipped by the existing no-base rule until its next recorded `BookSnapshot`, which restarts the chain.
>     - A `no_base_snapshot` mark of `stream_book_deltas` runs from the break until that snapshot. A close or `Status(Closed)` ends it like the start-of-session mark. A break while the instrument's watch span is closed starts no mark; the mark starts when the span reopens (A7.6 item 5).
>     - Breaks are counted in a new `RecorderStats::chain_breaks: u64`. A break logs at most one `debug` line, with no field from the envelope (SPEC-0036 A1 R2).
>   - *Coverage (§4.6.6 `stream_book_deltas` exception, widened).* Delta coverage excludes every no-base span of the instrument: before its first recorded snapshot in the session, as before, and from each break until the next recorded snapshot. Without this, Live evidence would cover the span, and the mark would never label a gap.
>   - *Result.* Replay never applies post-loss deltas to a pre-loss base. Asked for a time inside a no-base span, `reconstruct_book_from_segments` returns the last book recorded before the break: stale, but consistent and uncrossed. The ledger shows the span as `recorder_dropped`, `over_budget` or `no_base_snapshot`, by priority.
> - **A7.2 — Readers still consult the gaps (Q1, option C).** The doc comments of the writer's `snapshot_id` field and of `reconstruct_book_from_segments` replace the "open Architect decision" caveat with the A7.1 rule. They also say that a book rebuilt inside a `recorder_dropped`, `over_budget` or `no_base_snapshot` gap is the pre-gap book and that readers decide from the ledger whether to trust it. §4.6.9 says the same.
> - **A7.3 — The empty-book marker row (§4.0.4 note, §4.6.2, §4.6.9; Q2, option (a)).**
>   - *Writer.* A `BookSnapshot` with no bids and no asks writes exactly one row into `stream_book_snapshots`. The row carries the snapshot's `instrument_key`, `timestamp_ns`, `received_at_ns`, `snapshot_id` and `sequence`, with `side = 0`, `level = 65535` (`u16::MAX`), `price = 0.0` and `size = 0.0`. It counts as one row everywhere rows are counted (segment rows, `budget_discarded`, `late_discarded`, `late_rows`). A non-empty snapshot never writes one.
>   - *Why it is unambiguous.* Core validation rejects a snapshot level with `size <= 0.0` (`OrderBookSnapshot` validation in `sentinel_core::datahub`), so no real level row has `size == 0.0`. A row is the marker iff `level == u16::MAX && size == 0.0`. The frozen columns, their types and `sentinel.schema_version = "1"` are unchanged.
>   - *Readers.* `reconstruct_book_from_segments` treats a marker row as "this snapshot exists and has zero levels". The snapshot becomes a replay base like any other, and the marker never becomes a level. SA-5 readers (X2) and every other reader of `stream_book_snapshots` MUST treat a marker row as "the book is empty at this snapshot" and MUST NOT return it as a level, like the §4.6.3 read rule. The convention lives inside the frozen SPEC-0011 columns: no column, type or schema version changes. The existing fallback (a delta's `snapshot_id` with no snapshot rows starts from an empty book) stays for segments written before A7.
>   - *Migration.* None. No composition root has run the recorder yet (gap G1), so no production segment exists.
> - **A7.4 — Closed boundary of the code PR.** Only these files may change:
>   - `crates/sentinel-providers/src/stream/recorder/writer.rs`: the A7.1 breaks, the widened delta coverage, the A7.3 marker row and the A7.2 doc comment.
>   - `crates/sentinel-providers/src/stream/recorder/segment.rs`: the A7.3 reader rule and the A7.2 doc comment.
>   - `crates/sentinel-providers/src/stream/recorder/mod.rs`: `RecorderStats::chain_breaks` and its doc; `Cmd::Event` carries the `dropped_events` count read before the envelope is queued, `RecorderHandle::record` reads it, and `run_batch` passes it to `Writer::ingest` (A7.6 item 1).
>   - `crates/sentinel-providers/src/stream/recorder/ledger.rs`: the doc comment of `GapReason::NoBaseSnapshot` only, widened to the A7.1 spans (A7.6 item 6).
>   - `crates/sentinel-providers/src/stream/recorder/tests.rs`: the A7.5 tests.
>
>   The rest of `ledger.rs`, `rollup.rs`, `ws_supervisor.rs`, every venue module, `sentinel-core` (the schema doc comment included), `Cargo.toml` and `Cargo.lock` are unchanged.
> - **A7.5 — Tests (§7, new A7 criterion; synthetic data only, never `kalshi`).**
>   - A full channel between a recorded snapshot and later deltas: no delta after the drop carries the pre-drop `snapshot_id`; they are skipped until the next snapshot; the sealed ledger of `stream_book_deltas` has a `recorder_dropped` gap and then a `no_base_snapshot` gap that ends at that snapshot; every instrument with a running chain is cleared, not only the one whose envelope revealed the drop (two instruments; the second sends nothing in the backlog around the drop, so its first delta after the drop is still skipped), and `chain_breaks` counts each of them; and replay inside the span returns the pre-drop book while replay after the next snapshot returns the new book.
>   - A delta discarded over budget, and a snapshot discarded for a dropped partition, each break only their own instrument; another instrument's chain and coverage are unchanged.
>   - A lost `Trade` breaks nothing, and an instrument with no running chain is not counted.
>   - An empty snapshot after a non-empty one, with no later delta, writes exactly one marker row (`side 0`, `level 65535`, `price 0.0`, `size 0.0`, asserted on the segment's columns). Replay at or after it returns an empty book (no bids, no asks), not the older non-empty book. A snapshot with levels writes no marker, and an empty snapshot followed by deltas replays to exactly those deltas' levels.
>   - A snapshot queued before a drop does not restart the chain for deltas queued after it (A7.6 item 1), and a stale row discarded for a dropped partition keeps the coverage of deltas already recorded on the running chain (A7.6 item 2).
> - **A7.6 — Errata from the clean-context review of the code PR (2026-12-09, Architect).** A7.1, A7.4 and A7.5 are corrected in place above, and §4.6.2, §4.6.5, §4.6.6, §4.6.7 and §7 below; this item lists why.
>   1. **A channel drop is placed in channel order (A7.1 (i)).** As first written, the writer broke the chains when it noticed the increase of `dropped_events`. A drop happens only while the channel is full, so up to `channel_capacity` envelopes queued **before** the lost one were still waiting. A snapshot among them then restarted the chain, and deltas queued after the loss were stamped with that pre-loss base: the defect A7 exists to prevent. The tee now reads `dropped_events` just before `try_send` and queues it with the envelope (`Cmd::Event(envelope, dropped)`). The writer breaks every running chain at the first envelope whose count is higher than the last it processed. The `recorder_dropped` mark runs from the highest `received_at_ns` processed before that envelope to that envelope (§4.6.6). The flush claim still reads the live counter for the mark, but never breaks a chain there, because envelopes queued before the drop may still be waiting. *Known limit:* with concurrent producers, a drop that happens between one producer's read and its send is seen one envelope later; closing that window would need a lock on the WebSocket path, which §4.6.2 forbids. The `record` doc says so.
>   2. **Break time of a discarded row (A7.1 (ii), (iii)).** A row discarded for a dropped partition is late by definition, so its own `received_at_ns` can be days old. Breaking there would remove the coverage of deltas already recorded correctly on the running chain. The break is at the highest `received_at_ns` processed so far, which includes the discarded envelope.
>   3. **The 1 ns stamp rule survives a break.** The existing rule (a snapshot stamped at or before the previous one is recorded 1 ns after it, so replay never merges two snapshots) is keyed on the newest snapshot id recorded in the session, which a break does not clear. Without this, a post-break snapshot with a repeated stamp would merge into the pre-break book.
>   4. **Loss counters after a break.** Once a chain is broken, the instrument's later deltas are skipped by the §4.6.2 no-base rule, which runs before the over-budget and dropped-partition checks, so they count in neither `budget_discarded` nor `late_discarded`. Only the row that caused the break is counted there. Snapshots, trades and stats rows are counted as before. §4.6.5, §4.6.7 and the §7 A3 criterion say so.
>   5. **A break while the watch span is closed** clears `snapshot_id` and counts in `chain_breaks`, but opens no `no_base_snapshot` mark until the span reopens, like the start-of-session mark.
>   6. **Boundary (A7.4).** `mod.rs` also carries the item 1 plumbing, and the doc comment of `GapReason::NoBaseSnapshot` in `ledger.rs` is widened to the A7.1 spans. No other `ledger.rs` line changes.

---

## 1. Goal

Build Sentinel's low-latency WebSocket streaming layer inside `crates/sentinel-providers/src/stream/`, parsing frames with **`sonic-rs`** SIMD JSON. It covers:

- **Polymarket**: CLOB WebSocket, plus the Gamma API and the CLOB REST `/book` for discovery and resync, and **Data API `/v2`** only.
- **Kalshi**: a WebSocket handshake signed with Ed25519 or RSA-PSS, plus keyless public REST.
- **Crypto perpetuals** on **Binance** (USDⓈ-M) and **Hyperliquid**, normalized for tick size, funding rate and lot units.
- **Finnhub Free WS**, with a hard cap of 50 symbols.

It is paired with a lightweight local recorder that writes Zstd-compressed Parquet snapshots and deltas of microstructure and prediction-market books. The recorder uses the frozen core schemas and partitioning (§4.0). Its partitions are sealed and SHA-256-verified, and late data creates a new version instead of a rewrite. It keeps a coverage and gap ledger with reasons, survives a crash at any step through a journal, and stays within a disk byte budget (A3).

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
  - `crates/sentinel-providers/src/stream/recorder/**` *(local Zstd/Parquet snapshot+delta recorder and replay; A3: journal, ledger, seal/versions, retention/budget, `rollup.rs`)*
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
- **Recorder exclusions (A3):**
  - A persisted bar dataset. It needs core `StreamDataset::TradeBars` (X1). Until then, bars are computed on read only (§4.6.8).
  - Any backfill writer, and deduplication against sealed rows.
  - Session-calendar expectations: B3 half sessions, holidays (P-03). Every recorded venue is 24/7.
  - Compacting the segments of a sealed partition into fewer files.
  - Off-machine mirroring.
  - Any read API outside `src/stream/**` (SA-5, X2).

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
| `stream_book_snapshot_arrow_schema()` | `instrument_key`, `timestamp_ns`, `received_at_ns`, `snapshot_id: UInt64`, `sequence: UInt64`, `side: UInt8` (0 bid, 1 ask), `level: UInt16` (0 = best), `price: Float64`, `size: Float64`. An empty snapshot is one marker row with `side = 0`, `level = 65535`, `price = 0.0`, `size = 0.0` (A7.3); no level row has `size == 0.0` |
| `stream_book_delta_arrow_schema()` | `instrument_key`, `timestamp_ns`, `received_at_ns`, `snapshot_id: UInt64` (base snapshot), `sequence: UInt64`, `side: UInt8`, `price: Float64`, `size: Float64` (0 removes) |
| `stream_trade_arrow_schema()` | `instrument_key`, `timestamp_ns`, `received_at_ns`, `price: Float64`, `size: Float64`, `aggressor: UInt8` (0 buy, 1 sell, 2 unknown), `is_liquidation: Boolean`, `trade_id: Utf8?` |
| `stream_perp_stats_arrow_schema()` | `instrument_key`, `timestamp_ns`, `received_at_ns`, `mark_price: Float64?`, `index_price: Float64?`, `open_interest_base: Float64?`, `funding_raw_rate: Float64?`, `funding_interval_secs: UInt32?`, `funding_rate_8h: Float64?`, `funding_apr: Float64?`, `next_funding_ns: Int64?` |

`received_at_ns` is the first-capture instant, the stream analogue of `known_at`. Readers filter `received_at_ns <= as_of` (Rule D3 spirit).

### 4.1 Resilient WebSocket Supervisor (`src/stream/ws_supervisor.rs`)

- It runs over `tokio-tungstenite` 0.30. Production URLs are `wss://` with the crate's rustls **ring** provider and **native roots**: use `connect_async` or `connect_async_tls_with_config(.., connector = None)` and never build a `webpki-roots` config. Tests use loopback servers: an in-memory duplex transport under `tokio::time::pause`, plus at least one plaintext `ws://127.0.0.1:<port>` test through the production connector (`tokio_tungstenite::accept_async`; A4.10).
- Set a `WebSocketConfig` with explicit bounds: `max_message_size` ≤ 16 MiB and `max_frame_size` ≤ 4 MiB.
- Read and write go through `futures_util::{StreamExt, SinkExt}` split halves. Writes are serialized through one bounded `tokio::sync::mpsc` writer task, so no lock is held across `.await`.
- **Heartbeats, per venue.** Venue replies are **not** data frames.

  | Venue | Heartbeat | Notes |
  |---|---|---|
  | Polymarket | text `PING` every **10 s**, expects `PONG` | — |
  | Hyperliquid | `{"method":"ping"}` every **20 s** | the server closes the connection after 60 s with no client message |
  | Kalshi, Binance, Finnhub | answer server ping frames with pongs | tungstenite's auto-pong must be flushed by the writer task |
  | Binance | proactive reconnect after **23 h 50 m** | sessions are capped at 24 h |

- **Reconnect:** wait `rate_limit::backoff_with_jitter(attempt, rand::random())`, starting at 50 ms and capped at 30 s. `attempt` resets once a session has stayed connected for ≥ 60 s (A4.8).
- **>30 s silence staleness rule** (`crates/sentinel-providers/AGENTS.md` §3). Silence is measured **per connection** with `tokio::time::Instant`, over parsed venue **data** frames only; heartbeats, pongs and subscription acknowledgements do not count. When a connection exceeds `FreshnessBadge::STREAM_SILENCE_STALE_AFTER`:
  1. Publish `MarketTickPayload::Status(StreamStatusUpdate { state: Stale, silent_for_ms, .. })` with `freshness: FreshnessBadge::Stale` on every topic the connection carries.
  2. Drop the connection, then reconnect with backoff and resubscribe.
  3. Publish `Status(Resyncing)` and buffer incoming deltas. The buffer is bounded; on overflow, restart the resync.
  4. Fetch the venue snapshot (§4.2–§4.5).
  5. Apply the buffered deltas whose sequence is after the snapshot. Drop older ones. A sequence gap triggers another resync.
  6. Publish `BookSnapshot` with `freshness: Live`, then resume publishing deltas as `Live`.

  The same resync path runs on **every** reconnect, whatever its cause. Deltas are never applied to an unsynced book.
- **Freshness on stream envelopes (per topic, A4.3):** `Live` (`A`) while the topic's data flows; for a book topic, only once its book is synced. A silence or a reconnect publishes `Status(Stale)` / `Status(Resyncing)` on every topic of the connection (steps 1 and 3). After that, a book topic stays non-`Live` (`S`/`STALE`) until its resync snapshot is published. Trade and stats topics are published `Live` as soon as their frames arrive again, even while the same instrument's book resyncs. `Status(Closed)` (with `freshness: Stale`) for a resolved or expired market. `DelayedShort` and `DelayedEod` are never used here.
- **Keepalives (A2):** while a connection is up (for a book topic: while its book is synced, A4.3) and its data silence is ≤ `STREAM_SILENCE_STALE_AFTER`, every topic it carries that has published nothing for **10 s** receives one `Status(StreamStatusUpdate { state: Live, silent_for_ms: <connection data silence in ms>, .. })` with `freshness: Live`, at most one per topic per 10 s. Keepalives take the next `sequence` of their topic like any envelope, are never recorded (§4.6), and stop as soon as the connection goes `Stale`. The SPEC-0006 watchdog counts them as receipts for its silence clock.
- Connectors publish a periodic `BookSnapshot` from their local book every **60 s** (configurable), plus one after every resync, plus one after the DataHub rejects one of the connector's `BookDelta`s with `CoreError::Provider` (for example a ring overflow, a delta while the hub's book awaits a snapshot, or a closed hub; A4.5). That snapshot comes from the local book on the first housekeeping tick at least 1 s after the instrument's previous snapshot of any kind, and only while the book is synced. It never triggers a REST call. A `CoreError::InvalidTopic` rejection (an out-of-order sequence, which a snapshot cannot fix) triggers none. Subscribers and the recorder can therefore rebuild state without venue REST calls. A resync snapshot carries the venue snapshot's own event time. A periodic local snapshot carries, as `timestamp_ns`, the venue event time of the newest data frame received on its connection: one connection delivers frames in order, so the book is known-complete up to that instant.
- **Snapshot-now handle (A5):** a supervisor exposes a "snapshot now" request handle, so a consumer can ask for a base `BookSnapshot` without waiting for the next periodic snapshot.
  - *Where it comes from:* `Supervisor::snapshot_requests(&self) -> SnapshotRequests` (`#[must_use]`) on the `Supervisor` that each venue `supervisor()` builder returns, taken before `Supervisor::run_until` consumes the supervisor. `StreamCore::snapshot_requests(&self) -> SnapshotRequests` returns the same handle for a bare core. The builders, `Supervisor::new`, `StreamCore::new` and `SupervisorConfig` are unchanged.
  - *Handle:* `pub struct SnapshotRequests` (in `stream::ws_supervisor`; `Debug + Clone`, `Send + Sync + 'static`, one `Arc` inside, so every clone shares the same flags). `request_instrument(&self, instrument: &InstrumentKey) -> bool` names an instrument; `request_topic(&self, topic: &DataHubTopic) -> bool` names its book topic and matches only that topic. A request is one atomic store per matching instrument: it never blocks, never awaits and takes no lock, so any task or thread may call it.
  - *Unknown requests:* a request that names no book instrument of the supervisor (an unknown key, or a trade or stats topic) returns `false` and increments `SupervisorStats::snapshot_requests_ignored`. There is no typed error. A matching request returns `true` and increments `SupervisorStats::snapshot_requests`.
  - *Pending flag:* a request sets the instrument's pending flag; repeated requests coalesce into it. At each housekeeping pass (`HOUSEKEEPING_TICK`, 250 ms) the supervisor takes the flag. On an active, synced book it becomes the same "snapshot due" flag as a rejected `BookDelta` (previous bullet), and a `BookSnapshot` from the local book, with the same timestamp and sequence derivation as the periodic snapshot, is published on the first housekeeping pass at least `REJECTED_DELTA_SNAPSHOT_MIN` (1 s) after the instrument's previous snapshot of any kind. A request inside that window is therefore never dropped and yields one snapshot when the window ends, whatever the request rate.
  - *Unsynced book:* a request taken while the book is unsynced (resync in progress) or inactive is **dropped**, not deferred, because the resync ends with its own `BookSnapshot`. Starting a resync (which includes every session start) also clears a pending flag, and housekeeping does not run between sessions, so a request made then is cleared by the next session's resync.
  - *Answered by any snapshot:* every `BookSnapshot` the supervisor publishes for the instrument (resync base, synced venue snapshot, periodic, rejected-delta or requested) clears its pending flag and its "snapshot due" flag, because it answers every request made before it.
  - *Never REST:* a requested snapshot never calls `VenueAdapter::fetch_snapshot`, so it never goes through the SPEC-0028 gateway, breaker or admission (SPEC-0028 X-07a) and cannot cause venue load, whatever the request rate.
  - *Callers:* the SPEC-0026 host routes `datahub.request_snapshot` and its own ingest-overflow requests here through `request_topic` (SPEC-0026 A1). A test or bench composition (the only in-process kind, per S1) drains the SPEC-0006 broker's base-wanted accessor (SPEC-0006 §4.2.2, A6) and calls the handle directly.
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
  | `best_bid_ask` | consistency check against the local book; never published (a mismatch is counted in `top_of_book_mismatches`; A4.2) |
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
    4. The first applied event must satisfy `U <= lastUpdateId + 1` and `u >= lastUpdateId` (Binance USDⓈ-M; A4.1).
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
  3. **Contract and lot units:** `LotMultiplier::from_symbol(venue, symbol) -> u64` reads the deterministic prefixes `1000000`, `100000`, `10000`, `1000`, `1M` and `k` (Hyperliquid, lowercase `k` followed by an uppercase letter). It feeds `price_per_coin = price / m` and `size_base = qty * m`. Examples: `1000PEPEUSDT` → 1,000, `kPEPE` → 1,000, `1MBABYDOGEUSDT` → 1,000,000. The `VenueSymbol` keeps the native ticker. Each segment's Parquet key-value metadata records the multiplier and tick rule (`sentinel.lot_multiplier`, `sentinel.tick_rule`). `sentinel.tick_rule` names the venue's tick-rule descriptor, meaning which venue-native grid the connector enforced. It is not a per-instrument tick (A4.7).

### 4.5 Finnhub Free WebSocket Connector (`src/stream/finnhub/` + `provider.toml`)

- **Manifest:** `id = "finnhub"`, `region = "US"`, `asset_classes = ["EQ"]`, `protocols = ["rest", "ws"]`, `pit_vintages = false`, `byok_required = true`, `commercial_redistribution_allowed = false` *(personal/non-commercial BYOK isolation, `crates/sentinel-providers/AGENTS.md` §4)*, `contract_tests = ["src/stream/finnhub/mod.rs"]`, `[rate_limit] kind = "fixed_window"`, `requests = 60`, `per_seconds = 60`, `burst = 30`.
- **Subscription cap:** a hard limit of **50 simultaneous symbols**, counted as unique symbols per connector instance and checked **before** any network I/O. Exceeding it returns `StreamError::SubscriptionLimitExceeded { max: 50, requested }`.
- **Token handling:** the token travels in the WebSocket URL (`wss://ws.finnhub.io?token=…`). One function builds that URL from a `SecretString`. Logs carry the host only. A `tracing-subscriber` capture test asserts that the token never appears.
- **Trade frames** (`{"type":"trade","data":[{s,p,v,t,c}]}`) become `TradeTick { instrument: InstrumentKey::Figi(..), aggressor: Unknown, .. }` on `market:trade:<FIGI>`, published `Live` (`A`).
  - Symbols resolve once, at subscribe time, through `EntityResolver::resolve_vendor_ticker(&ProviderId::new("finnhub")?, symbol)`. An unresolved symbol fails the subscription with `ProviderError::Unresolved`.
  - No quote is fabricated, because the free WebSocket carries trades only.

### 4.6 Local Microstructure & Prediction-Market Recorder (`src/stream/recorder/`)

#### 4.6.1 API

```rust
pub struct RecorderConfig {
    pub parquet_root: PathBuf,            // = StorageConfig::parquet_root, injected by the composition root
    pub clock: Arc<dyn Clock>,            // A3: official::clock::Clock; seal, liveness and retention time
    pub channel_capacity: usize,          // default 16_384
    pub max_buffered_bytes: usize,        // default 32 MiB (hard RAM ceiling incl. open row groups)
    pub max_rows_per_segment: usize,      // default 250_000
    pub max_segment_age: Duration,        // default 60 s; also the flush-tick period (§4.6.4)
    pub zstd_level: i32,                  // default 3
    pub seal_grace: Duration,             // A3: default 10 min (§4.6.5)
    pub disk_budget_bytes: u64,           // A3: default 8 GiB; 0 → StreamError::Recorder (§4.6.7)
    pub retention: RetentionPolicy,       // A3 (§4.6.7)
}
impl RecorderConfig { pub fn new(parquet_root: PathBuf) -> Self } // every default, clock = official::clock::system_clock()
pub struct RetentionPolicy {              // keep_days per dataset; None = never age-dropped
    pub book_deltas: Option<u32>,         // default Some(7)
    pub book_snapshots: Option<u32>,      // default Some(30)
    pub trades: Option<u32>,              // default None
    pub perp_stats: Option<u32>,          // default None
}
pub struct RecorderHandle { /* bounded mpsc sender + join handle + shared atomics */ }
impl RecorderHandle {
    /// A3: async. Takes the root lock and runs recovery (§4.6.4) before the first event is accepted.
    pub async fn spawn(cfg: RecorderConfig) -> Result<Self, StreamError>;
    pub async fn watch(&self, topic: &DataHubTopic) -> Result<(), StreamError>;   // A3: Perp*/Prediction* only; A6: never kalshi
    pub async fn unwatch(&self, topic: &DataHubTopic) -> Result<(), StreamError>; // A3; A6: never kalshi
    pub async fn flush(&self) -> Result<(), StreamError>;   // A3: runs one flush tick now (§4.6.4)
    pub fn stats(&self) -> RecorderStats;                   // A3: lock-free read of atomics
    pub async fn shutdown(self) -> Result<RecorderStats, StreamError>; // final flush tick; does not seal early
}
pub struct RecorderStats {
    pub rows_written: u64, pub segments_committed: u64, pub dropped_events: u64,
    // A3
    pub partitions_sealed: u64, pub versions_created: u64, pub late_rows: u64, pub late_discarded: u64,
    pub gaps_recorded: u64, pub budget_discarded: u64, pub bytes_on_disk: u64, pub over_budget: bool,
    pub recovery: RecoveryReport,
    // A7.1
    pub chain_breaks: u64,
}
pub struct RecoveryReport { pub journals_replayed: u64, pub segments_completed: u64, pub segments_abandoned: u64,
    pub tmp_removed: u64, pub open_ledgers_removed: u64, pub dropped_files_removed: u64, pub unreferenced_ignored: u64 }
/// A6: the `StreamError::Recorder` message (prefix) of every refusal of venue `kalshi`.
pub const KALSHI_NEVER_RECORDED: &str = "venue kalshi is never recorded (owner decision #45)";
/// Tee: forwards to `inner` and records recordable payloads (one envelope clone per recorded event).
pub struct RecordingPublisher<P> { /* inner: P, recorder: RecorderHandle */ }
impl<P: DataHubPublisher + Sync> DataHubPublisher for RecordingPublisher<P> { /* … */ }
pub fn reconstruct_book_from_segments(segments: &[PathBuf], instrument: &InstrumentKey, at_ns: i64)
    -> Result<OrderBookSnapshot, StreamError>;
pub fn partition_segments(partition_dir: &Path) -> Result<Vec<PathBuf>, StreamError>;         // A3, §4.6.9
pub fn verify_partition(partition_dir: &Path) -> Result<PartitionManifest, StreamError>;      // A3, §4.6.5
pub fn trade_bars_from_segments(segments: &[PathBuf], instrument: &InstrumentKey, from_ns: i64, to_ns: i64,
    as_of_received_ns: i64, interval_secs: u32) -> Result<Vec<TradeBar>, StreamError>;        // A3, §4.6.8
```

#### 4.6.2 What is recorded

- **Recorded topics:** those whose `DataHubTopic::asset_class()` is `PERP` or `PM`.

  | Payload | Dataset |
  |---|---|
  | `BookSnapshot` | `StreamDataset::BookSnapshots` |
  | `BookDelta` | `BookDeltas` |
  | `Trade` | `Trades` |
  | `PerpStats` | `PerpStats` |

  `Status` and `Quote` produce no rows. `Status` still drives the ledger (§4.6.6). Finnhub (EQ, non-commercial) is **never** recorded. **Kalshi (PM) is never recorded either (A6; owner decision #45, SPEC-0036 A1).** The recorder refuses an envelope whose topic venue or `source_provider` is `kalshi` at every entry point (A6.4). `watch` and `unwatch` return `StreamError::Recorder(KALSHI_NEVER_RECORDED)`. The tee forwards the envelope to `inner` but never records it, and this is not a loss (no `dropped_events`, no mark). `PartKey::dir` refuses `venue=kalshi`, so no Kalshi file or directory is ever created, and no Kalshi value is ever logged. The partition is `sentinel_core::stream_partition_path(root, dataset, asset_class, &envelope.source_provider, utc_date(received_at_ns))`, where `utc_date` uses `jiff`.
- **`snapshot_id`:**
  - A snapshot row's `snapshot_id` is its envelope's `received_at_ns` as `u64`. It is unique per instrument and increasing across recorder restarts.
  - Every delta row carries the `snapshot_id` of the latest recorded snapshot of its instrument.
  - A delta whose instrument has no recorded snapshot yet in this recorder session is skipped and counted in a `tracing` counter (not in `dropped_events`). The next periodic snapshot (≤ 60 s) starts the chain, and the skipped span becomes a `no_base_snapshot` gap of `stream_book_deltas` (§4.6.6).
  - **A recorder loss breaks the chain (A7.1).** When the recorder loses a book row of an instrument whose chain is running, the instrument's `snapshot_id` is cleared, so its later deltas are skipped by the rule above until its next recorded snapshot. A row is lost when `dropped_events` increases (every instrument, at the first envelope queued after the drop, from the start of the `recorder_dropped` mark; A7.6 item 1), or when a `BookSnapshot` or `BookDelta` of the instrument is discarded over budget or for a dropped partition (that instrument, at the highest `received_at_ns` processed so far; A7.6 item 2). A Kalshi refusal, a late row written to a sealed partition and a lost trade, stats or status row are not losses. Each break counts in `RecorderStats::chain_breaks`. Replay therefore never applies post-loss deltas to a pre-loss base.
  - **Empty snapshot (A7.3).** A `BookSnapshot` with no bids and no asks writes exactly one marker row: `side = 0`, `level = u16::MAX` (65535), `price = 0.0`, `size = 0.0`, with the snapshot's key, timestamps, `snapshot_id` and `sequence`. A row is the marker iff `level == u16::MAX && size == 0.0`; core validation rejects real levels with `size <= 0.0`, so no level row matches. The marker counts as one row everywhere rows are counted.
- **Non-blocking I/O:**
  - Events flow through a bounded `tokio::sync::mpsc` channel.
  - A single writer task performs all file I/O inside `tokio::task::spawn_blocking`, with `std::fs` and `parquet::arrow::ArrowWriter`.
  - `WriterProperties` set `Compression::ZSTD(ZstdLevel::try_new(zstd_level)?)` and the key-value metadata `sentinel.schema_version = "1"`, `sentinel.venue` and `sentinel.tick_rule` (the venue's tick-rule descriptor, not a per-instrument tick; A4.7).
  - `RecordingPublisher` uses `try_send`. When the channel is full it increments `dropped_events`, logs a warning and records the loss in the ledger (§4.6.6). It **never** blocks the WebSocket read loop.
  - `watch`, `unwatch` and `flush` use `send().await`, so they are never dropped and stay ordered with events.

#### 4.6.3 On-disk layout and partition states

```
<parquet_root>/
  stream_<dataset>/asset_class=<CODE>/venue=<id>/date=<YYYY-MM-DD>/    (= stream_partition_path, §4.0.4)
    seg-<first_received_ns:020>-<writer_seq:06>.parquet    a segment: immutable once renamed
    seg-….parquet.tmp                                      a segment being written
    _open.json                                             ledger of an OPEN partition
    _v0001.manifest.json, _v0002.manifest.json, …          SEALED versions (the highest is current)
    _dropped.json                                          tombstone of a DROPPED partition
  _stream_recorder/
    .lock                         std::fs::File::try_lock: one recorder per root, released by the OS on a crash
    state.json                    alive_until_ns, next writer_seq, next flush_seq, watch spans
    journal/<flush_seq:020>.json  pending flush intents (§4.6.4)
```

- **Names and states:**
  - `writer_seq` and `flush_seq` persist in `state.json`, so names never repeat across restarts.
  - No rename ever overwrites an existing `.parquet` or manifest. If the target exists, the result is `StreamError::Integrity`.
  - States move forward only: **open** → **sealed** (version 1, 2, …) → **dropped**.
  - Every `_`-prefixed file is control metadata and never Parquet data.
- **Control files** (`_open.json`, manifests, tombstones, `state.json`, journals):
  - They are `serde` structs with `#[serde(deny_unknown_fields)]`, written as `sonic_rs::to_vec` bytes. Fields are in declaration order, vectors are sorted as §4.6.5 says, and the files contain no floats. Equal inputs and clock therefore give byte-identical files.
  - Each one is written atomically: `<name>.tmp` → `sync_all` → `std::fs::rename` → a best-effort parent-directory fsync on Unix.
  - On Windows, the rename is retried up to 20 times, 50 ms apart, on `ErrorKind::PermissionDenied`, because a reader may briefly hold the file open. This runs inside `spawn_blocking`.
  - `detail` strings are English, at most 200 bytes, and never contain a URL, token or key.
- **Read rule** (also binding on SA-5, X2):
  - A dropped partition has no rows.
  - A sealed partition's rows are exactly the segments listed by its highest manifest.
  - An open partition's rows are exactly the segments listed in `_open.json`.
  - `.tmp` files and unlisted segments are never read.

#### 4.6.4 Flush tick, journal and crash recovery

- **When a flush tick runs:** every `max_segment_age` (`tokio::time::interval`), on `flush()` and on `shutdown()`. A rotation between ticks (on `max_rows_per_segment` or a UTC-date change) commits that one segment through the same sequence, with an empty ledger delta.
- **The sequence** (all inside `spawn_blocking`):
  1. Before a timer flush, the writer task drains the channel without blocking. Every drained command (event, `flush`, `shutdown`) goes through the same batch path, and a drained `shutdown` is honoured (A4.4). Then set `claim_until_ns = clock.now()`. Close every open buffer into `seg-….parquet.tmp` through a `Write` wrapper that feeds `sha2::Sha256` and counts bytes (`ArrowWriter::into_inner` returns it), then `sync_all`. Record `name`, `sha256` (lower-case hex), `bytes`, `rows`, `min_received_ns` and `max_received_ns`.
  2. Atomically write `journal/<flush_seq:020>.json`. It holds the segments (with partition paths relative to the root, using forward slashes), the per-partition ledger delta (coverage and reason marks up to `claim_until_ns`), the watch changes and `alive_until_ns = claim_until_ns`.
  3. Rename each `.tmp` to `.parquet`, then fsync the parent directory on Unix.
  4. **Apply:**
     - An open partition gets its `_open.json` rewritten (segments added, coverage merged, marks added).
     - A sealed partition gets its next manifest version (§4.6.5).
     - `state.json` is rewritten.
  5. Delete the journal file.
  6. Seal due partitions (§4.6.5). If ≥ 300 s have passed since the last retention pass, run one (§4.6.7).
- **Coverage claim rule:** coverage enters a ledger only in step 4 of the flush that committed every row received up to its `claim_until_ns`. The ledger never vouches for rows that are not on disk. The claim covers every envelope the writer received before it. Envelopes still in flight at the claim (stamped by a producer but not yet sent, or queued after the drain) are not vouched for by this flush. They are committed by the next flush; if the process dies first, the ledger can show coverage over their instants without their rows. That residual window is bounded by `channel_capacity` plus the producers' in-flight envelopes, and lasts at most one `max_segment_age` (A4.4).
- **Recovery** runs in `spawn` after the lock is taken, before the first event:
  1. **Replay journals** in `flush_seq` order. For each listed segment:
     - A `.parquet` with a matching SHA-256 is kept.
     - Otherwise, a `.tmp` with a matching SHA-256 is renamed (`segments_completed`).
     - Otherwise the segment is abandoned (`segments_abandoned`), and the journal's coverage delta for that segment's partition is discarded.

     Then step 4 is re-applied idempotently (set union; a manifest version that already lists the segments is not rewritten), and the journal is deleted (`journals_replayed`).
  2. **Delete** every remaining `*.tmp` under `stream_*` and `_stream_recorder` (`tmp_removed`).
  3. **A partition with both a manifest and `_open.json`:** delete `_open.json` (`open_ledgers_removed`). The manifest is the seal's commit point.
  4. **A partition with `_dropped.json`:** delete any remaining `seg-*.parquet` (`dropped_files_removed`).
  5. **Downtime:** if `state.json` exists, add a `collector_off` mark over `[alive_until_ns, clock.now())` to every partition that a watch span open at `alive_until_ns` expects (§4.6.6). A partition with no data gets an `_open.json` with zero segments.
  6. **Byte count:** rebuild `bytes_on_disk`. A `seg-*.parquet` listed in no ledger is counted, never read and never deleted, and is logged once (`unreferenced_ignored`).

  Then seal due partitions and run one retention pass.

  **A6:** recovery never writes for venue `kalshi` (A6.4 item 6; a span matches by its `venue` or its `instrument_key` venue, ignoring case).
  - Kalshi spans restored from `state.json` are dropped before step 1, and `state.json` is rewritten atomically at once when any was dropped.
  - Step 1 drops Kalshi spans from each journal's `state` before applying it. A journal naming a `kalshi` partition fails `spawn` with `StreamError::Recorder("<KALSHI_NEVER_RECORDED>: pending journal <path>")` before any file is touched.
  - Step 2 deletes `*.tmp` files inside `venue=kalshi` partitions too.
  - The scan (steps 3, 4 and 6) skips `venue=kalshi` partitions, so they are never sealed, versioned, counted, written or purged.
  - When it skipped any, one `tracing::warn!` reports the count only: `partitions = <n>`, `"<n> partitions of a never-recorded venue under parquet_root; delete them (#45)"`.

#### 4.6.5 Sealing, SHA-256 and versions

- **Sealing:**
  - An open partition of UTC date `D` is due when `clock.now() ≥ start(D + 1) + seal_grace`.
  - Sealing computes its gaps (§4.6.6), atomically writes `_v0001.manifest.json`, then deletes `_open.json`.
  - A partition with zero segments is still sealed, so its gaps are kept.
- **Manifest (`PartitionManifest`, format 1):** fields in this order:
  - `format = "sentinel.stream_partition"`, `format_version = 1`;
  - `dataset`, `asset_class`, `venue`, `date` (the four directory values);
  - `version` (file `_v{version:04}.manifest.json`; readers parse the number);
  - `sealed_at_ns`;
  - `supersedes` (`null` | `{version, sha256}`);
  - `rows`, `bytes` (the sums over `segments`);
  - `segments`, sorted by `name`: `{name, sha256, bytes, rows, min_received_ns, max_received_ns}`;
  - `coverage`, sorted by `(instrument_key, start_ns)`: `{instrument_key, start_ns, end_ns}`;
  - `gaps`, sorted the same way: `{instrument_key, start_ns, end_ns, reason, detail, recorded_at_ns, filled_at_ns}`.

  A manifest's identity is the SHA-256 of its exact file bytes. `_open.json` (`OpenLedger`, `format = "sentinel.stream_partition_open"`) has the same partition fields, `segments`, `coverage` and `marks` (§4.6.6).
- **Immutability:** a manifest, and every segment it lists, is never modified after its rename. The recorder opens them read-only. Only a drop deletes segments (§4.6.7).
- **`verify_partition`:** returns `StreamError::Integrity { path, reason }` unless all of these hold:
  - every segment of the highest manifest exists, with its listed `bytes` and SHA-256;
  - `rows` and `bytes` equal the sums;
  - when `supersedes` is set, its `sha256` equals the SHA-256 of the previous manifest file.
- **Late correction makes a new version (never a rewrite):**
  - A **late row** is a recordable row whose `utc_date(received_at_ns)` names a sealed partition. This happens when the clock steps back, or when rows are still buffered as the seal happens.
  - Late rows go into new segment(s) in that directory, through the normal journal sequence. Step 4 then writes `_v{n+1}`:
    - `segments` = version *n*'s segments plus the new ones;
    - `coverage` = version *n*'s coverage plus the late evidence, clipped to `D`;
    - `gaps` = version *n*'s gaps, unchanged. Each gap that the new coverage covers **completely** gets `filled_at_ns = clock.now()` and keeps its reason and detail. A gap is never deleted.
    - `supersedes = {version: n, sha256: sha256(_v{n} bytes)}`.
  - Version *n* stays on disk byte-identical, and the versions share segment files.
  - Late evidence with zero late rows creates no version and is discarded.
  - A late row for a dropped partition is discarded (`late_discarded`). A delta of an instrument whose chain is broken is skipped by the §4.6.2 no-base rule first and is not counted there (A7.6 item 4).
  - Late rows are not deduplicated against sealed rows: a live capture never repeats an envelope (its `received_at_ns` and producer `sequence` are unique). A backfill writer is out of scope (§3).

#### 4.6.6 Coverage and gap ledger

- **Watch span** (per `VenueInstrumentKey` plus its asset class):
  - **Opened** by `watch(topic)`, or by the first recordable or `Status` envelope of the instrument.
  - **Closed** by `unwatch(topic)`, or at the `received_at_ns` of a `Status(Closed)` envelope.
  - A clean `shutdown` does **not** close spans, so the time the app is closed becomes `collector_off`.
  - Spans persist in `state.json`. Closed spans are pruned once they end before the start of every open partition.
- **Expected span** for a partition `(dataset, asset_class, venue, D)`: for each instrument of that asset class and venue, its watch spans ∩ `[start(D), start(D+1))`. `stream_perp_stats` expects only `PERP` instruments.
- **Coverage:**
  - **Evidence:** an envelope of the instrument received at `t` with `freshness == Live` (a data payload or a `Status(Live)` keepalive) covers `[t, min(t + STREAM_SILENCE_STALE_AFTER, r))`. Here `r` is the `received_at_ns` of the instrument's next non-`Live` `Status`.
  - **Per dataset:** coverage per `(dataset, instrument)` is the union of these half-open intervals, merged when they overlap or touch, and clipped to `D` and to `claim_until_ns`.
  - **`stream_book_deltas` exception:** its coverage excludes every no-base span of the instrument: before its first recorded `BookSnapshot` in the recorder session, and from each chain break (§4.6.2, A7.1) until its next recorded `BookSnapshot`.
  - **Lost spans are subtracted:** spans of `recorder_dropped` and `over_budget` marks are subtracted from every coverage.
- **Reason marks** (`ReasonMark { instrument_key: Option<String> /* None = every instrument */, start_ns, end_ns, reason, detail }`) are recorded when the condition happens and stored in `_open.json`. The reason type is `#[serde(rename_all = "snake_case")] pub enum GapReason { CollectorOff, OverBudget, RecorderDropped, SourceError, NoBaseSnapshot, NotServed }`.

  | `GapReason` (priority order) | Mark span | `detail` |
  |---|---|---|
  | `collector_off` | `[alive_until_ns, restart)`, from recovery step 5 (all instruments) | `"recorder not running"` |
  | `over_budget` | from the pause until the resume (§4.6.7) (all instruments) | `"disk budget exceeded"` |
  | `recorder_dropped` | `[last processed received_at_ns, received_at_ns of the first envelope queued after the drop)` around any increase of `dropped_events` (all instruments; A7.6 item 1) | `"<k> events dropped"` |
  | `source_error` | from a `Status(Stale)` or `Status(Resyncing)` of the instrument until its next `Live` evidence | `"stale silent_for_ms=<n>"` / `"resyncing"` |
  | `no_base_snapshot` | `stream_book_deltas` only: from watch start in the session until the first recorded snapshot, and from each chain break (A7.1) until the next recorded snapshot; a close ends it | `"no base snapshot"` |
  | `not_served` | no mark applies (watched, recorder up, no `Live` evidence) | `"watched but not served"` |

- **Gaps at seal:**
  - For each instrument, the gaps are the expected span minus coverage.
  - Pieces shorter than `GAP_TOLERANCE_NS = 1_000_000_000` (1 s) are dropped.
  - Each remaining piece is split at mark boundaries and labelled with the highest-priority overlapping mark (`not_served` if none).
  - `recorded_at_ns` is set to `clock.now()`.
  - A gap is never estimated or filled with data.
- **Mapping from PersonalBB's reasons:**
  - `collector_off`, `source_error` and `not_served` are kept.
  - `no_data` (an answer with zero bars) has no stream equivalent: a `Live` instrument with no trades is covered, because the market was quiet.
  - `not_applicable` is dropped, because every PERP/PM instrument has a stream.
  - There are no holidays, because every recorded venue is 24/7. Venue maintenance appears as `source_error`.

#### 4.6.7 Retention and disk byte budget

- **`bytes_on_disk`** is the sum of the sizes of `seg-*.parquet` files in non-dropped partitions. JSON control files are excluded.
- **Retention pass** (after recovery, then at most every 300 s):
  1. **Age:** every sealed partition whose `D < today_utc − keep_days(dataset)` is dropped with reason `"age"`.
  2. **Budget:** if `bytes_on_disk > disk_budget_bytes`, sealed partitions are dropped with reason `"budget"` until `bytes_on_disk ≤ disk_budget_bytes * 9 / 10` (integer division):
     - oldest `D` first;
     - dataset order `book_deltas` → `book_snapshots` → `perp_stats`;
     - ties broken by `asset_class`, then `venue` (lexical).

     `stream_trades` and open partitions are **never** dropped by the budget. Trades become droppable only after X1, by a later amendment that rolls them up first.
  3. **Pause:** if the store is still over `disk_budget_bytes`, set `over_budget = true`:
     - every incoming recordable row is discarded (`budget_discarded`), except a delta of an instrument whose chain is broken, which the §4.6.2 no-base rule skips first (A7.6 item 4);
     - an `over_budget` mark is open;
     - one `tracing::warn!` is logged per transition.

     The pause clears at a later pass that finds `bytes_on_disk ≤ disk_budget_bytes * 9 / 10`.
- **Drop:**
  1. Atomically write `_dropped.json` (`format = "sentinel.stream_partition_dropped"`, partition fields, `dropped_at_ns`, `reason`, `version`, `rows`, `bytes`). This is the commit point.
  2. Delete the listed segments.
  3. Subtract their bytes from `bytes_on_disk`.

  Manifests stay, so coverage and gaps remain on record.

#### 4.6.8 OHLCV roll-up (`src/stream/recorder/rollup.rs`, pure)

```rust
pub const BASE_BAR_SECS: u32 = 60;
pub struct TradeBar {
    pub instrument: InstrumentKey,
    pub interval_secs: u32,               // positive multiple of BASE_BAR_SECS
    pub bar: sentinel_core::RawOhlcvBar,  // timestamp_ns = bucket start (venue event time); volume = Σ size
    pub n: u32,                           // non-empty 60 s base buckets inside the bar
    pub trade_count: u64,                 // trades aggregated
}
pub fn bars_from_trades(trades: &[TradeTick], interval_secs: u32) -> Result<Vec<TradeBar>, StreamError>;
pub fn rollup_bars(bars: &[TradeBar], interval_secs: u32) -> Result<Vec<TradeBar>, StreamError>;
```

- **`bars_from_trades` input filtering:**
  - Rows with `is_liquidation == true` are excluded. On Binance, `forceOrder` notices duplicate prints that `aggTrade` already carries.
  - Rows with `size == 0.0` are excluded.
  - For each instrument, only the **first** occurrence (in input order) of each `Some(trade_id)` is kept, so the first capture wins. Segment readers supply rows in received order.
- **Bucketing:**
  - The bucket is `timestamp_ns.div_euclid(interval_ns) * interval_ns`.
  - Within a bucket, rows are ordered by `(timestamp_ns, input index)`.
  - `open` is the first price, `high` the max, `low` the min, `close` the last, and `volume` = Σ `size` in that order.
  - `n` is the number of distinct non-empty 60 s buckets inside the bar.
  - An empty bucket has **no** row, and nothing is forward-filled.
  - Output is sorted by `(instrument Display, timestamp_ns)`.
- **`rollup_bars`:**
  - All inputs must share one `interval_secs`, and the target must be a multiple of it.
  - Bars are taken per instrument in `timestamp_ns` order. `open` comes from the first bar, `close` from the last, `high` is the max, `low` the min, and `volume`, `n` and `trade_count` are sums in that order.
- **`bars_from_trades(t, k)` for `k > 60`** is defined as `rollup_bars` over the 60 s bars of `t`: volume is summed per 60 s bucket first. The invariant `rollup_bars(bars_from_trades(t, 60)?, k)? == bars_from_trades(t, k)?` is therefore bit-exact for every multiple `k` of 60, with no float-reordering drift. This mirrors PersonalBB, whose 5 min read of a day still held at 1 min gives the same bars.
- **Errors:** `interval_secs == 0`, a non-multiple of 60, mixed input intervals or a non-multiple target return `StreamError::Recorder`.
- **Test vector:** synthetic, `T0 = 1_796_601_600_000_000_000` (2026-12-07T00:00:00Z). The instrument is `binance:BTCUSDT`. Rows are `(offset s, price, size, is_liquidation, trade_id)`, in received order:

  `(0, 100.0, 1.0, f, "1")`, `(10, 101.5, 0.5, f, "2")`, `(59, 99.25, 2.0, f, "3")`, `(61, 100.5, 1.0, f, "4")`, `(75, 100.75, 0.25, t, "L1")`, `(75, 100.5, 1.0, f, "4")`, `(250, 102.0, 4.0, f, "5")`, `(299, 101.0, 1.0, f, "6")`, `(300, 103.0, 0.5, f, "7")`.

  | interval | bucket start | O | H | L | C | V | n | trade_count |
  |---|---|---|---|---|---|---|---|---|
  | 60 s | T0 | 100.0 | 101.5 | 99.25 | 99.25 | 3.5 | 1 | 3 |
  | 60 s | T0+60 s | 100.5 | 100.5 | 100.5 | 100.5 | 1.0 | 1 | 1 |
  | 60 s | T0+240 s | 102.0 | 102.0 | 101.0 | 101.0 | 5.0 | 1 | 2 |
  | 60 s | T0+300 s | 103.0 | 103.0 | 103.0 | 103.0 | 0.5 | 1 | 1 |
  | 300 s | T0 | 100.0 | 102.0 | 99.25 | 101.0 | 9.5 | 3 | 6 |
  | 300 s | T0+300 s | 103.0 | 103.0 | 103.0 | 103.0 | 0.5 | 1 | 1 |

  The buckets `T0+120 s` and `T0+180 s` do not exist.

#### 4.6.9 Replay and read helpers

- **`partition_segments`** applies the §4.6.3 read rule. It returns segment paths in name order (empty for a dropped partition).
- **`reconstruct_book_from_segments`:**
  - It reads the given segments in name order with `parquet::arrow::arrow_reader::ParquetRecordBatchReaderBuilder`.
  - It takes the latest snapshot with `received_at_ns <= at_ns`, and applies the deltas with the same `snapshot_id` and `received_at_ns <= at_ns`.
  - **Empty-book marker (A7.3, also binding on SA-5, X2).** A marker row makes its `snapshot_id` a snapshot with zero levels: it is a replay base like any other snapshot, and it never becomes a level. A delta `snapshot_id` with no snapshot rows still starts from an empty book (segments written before A7).
  - **Gaps (A7.1, A7.2).** Inside a `recorder_dropped`, `over_budget` or `no_base_snapshot` gap of `stream_book_deltas`, the rebuilt book is the last book recorded before the gap: stale, never mis-chained. Readers decide from the ledger whether to trust it.
  - This preserves historical order books that Polymarket discards after resolution.
- **`trade_bars_from_segments`** reads `stream_trades` rows of `instrument` with `received_at_ns <= as_of_received_ns` (Rule D3) and `from_ns <= timestamp_ns < to_ns`, in segment order and then row order. It returns `bars_from_trades(rows, interval_secs)`.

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
  - `Integrity { path: String, reason: &'static str }` *(A3: a SHA-256, size or supersedes-hash mismatch, or a rename target that already exists; `path` is relative to `parquet_root`)*
  - `Io(#[from] std::io::Error)`
  - `Closed`
  - `Provider(#[from] ProviderError)`
  - `Core(#[from] CoreError)`

  `impl From<StreamError> for ProviderError` maps:
  - `SubscriptionLimitExceeded` to `Unsupported`;
  - `Protocol`, `SequenceGap` and `OffTick` to `Parse` (with the `ProviderError::parse(..)` helper);
  - `Signing` to `InvalidConfig`;
  - `Io`, `Recorder`, `Integrity` and `Closed` to `Transport`;
  - `Provider` and `Core` to their inner error (`Core` becomes `ProviderError::Core`).
- The test-only `CapturingPublisher` (`#[cfg(test)]`) implements `DataHubPublisher` over a `std::sync::Mutex<Vec<MarketTickEnvelope>>`. It is never locked across an `.await`, and every published envelope passes `MarketTickEnvelope::validate()`.

---

## 5. Performance & RAM Budget

- **`sonic-rs` frame parse plus microstructure normalization:** **≥ 50,000 frames/s** per core and **< 20 µs** p95 per frame. It is measured over ≥ 10,000 frames per venue, cycling recorded Polymarket, Binance and Hyperliquid fixtures; a fixture need not hold 10,000 distinct frames (A4.6). The gate is `stream::perf::frame_parse_p95_under_20us`, an `#[ignore]` test run in release mode (see §6; there is no Criterion bench, because `benches/` and `Cargo.toml` are protected). Hot paths avoid unnecessary `.clone()`. The only permitted clone is the recorder tee's single envelope copy.
- **Local Zstd/Parquet recorder:**
  - Its bounded buffer, open row groups included, stays **≤ 32 MiB RAM** (`max_buffered_bytes`).
  - **Zero dropped events** (`RecorderStats::dropped_events == 0`) under a **2,000 msgs/s** synthetic burst sustained for 10 s.
  - Zstd compression ratio **≥ 3.0×** on the L2 delta fixture. The ratio is `Σ column_chunk.uncompressed_size / Σ column_chunk.compressed_size` from the Parquet footer (`ParquetMetaData`), so it is deterministic.
  - **A3:** the two gates above hold with segment hashing, the journal, the ledger and sealing all enabled. They are not test-only switches.
  - **A3:** SHA-256 is computed while the segment is written, so sealing re-reads no segment. A flush tick costs one journal write plus one `_open.json` rewrite per touched partition. Recovery reads only the segments named by pending journals.
  - **A3:** the in-memory ledger (open coverage, marks and watch spans) is bounded by watched instruments × open partitions. It is outside `max_buffered_bytes`, which counts row buffers only.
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
  - **Supervisor:** under paused time, `> 30 s` without data frames (heartbeat replies excluded) publishes `Status(Stale)` with `FreshnessBadge::Stale` on every affected topic. It then reconnects with jittered backoff from 50 ms, resyncs and publishes a `Live` `BookSnapshot`. No delta is applied before the snapshot, and `MarketTickEnvelope::sequence` keeps increasing across reconnects. On a synced connection whose instrument is quiet for at least 25 s while other instruments keep the connection busy (the contract test runs 65 s, which also covers the periodic-snapshot clause; A4.9), the quiet instrument's topics receive exactly one `Status(Live)` keepalive per 10 s, and a periodic snapshot's `timestamp_ns` equals the newest venue event time on that connection.
  - **Snapshot-now handle (A5):** under paused time, tests in `stream/ws_supervisor.rs` prove that:
    - `snapshot_request_publishes_one_local_snapshot_per_window_without_rest`: the handle taken with `Supervisor::snapshot_requests()` before `run_until` is `Send + Sync + Clone + 'static`; a request by topic, long after the last snapshot, publishes one `BookSnapshot` from the local book (the applied delta is in it, stamped like a periodic snapshot) at the next housekeeping tick; two requests (by key and by topic) inside the 1 s window coalesce into one snapshot, published at the first tick after the window ends, and nothing more follows; a request for an unsynced instrument publishes nothing; requests for an unknown key or a non-book topic return `false`; no request calls `fetch_snapshot`; and `SupervisorStats::snapshot_requests` and `snapshot_requests_ignored` count both kinds;
    - `snapshot_request_on_an_unsynced_book_is_dropped_not_deferred`: a request taken during a resync is dropped and not carried past it, a request pending between sessions is cleared by the next session's resync, and a request on the synced book is honoured;
    - `a_snapshot_published_between_ticks_answers_a_pending_request`: a resync snapshot, and a synced venue WS snapshot, published before the next tick each answer a pending request (no second snapshot), and a later request is still honoured.
  - **Polymarket:** sends a text `PING` every `10 s`, subscribes with `custom_feature_enabled: true`, rejects any `/v1` Data API path, runs a REST `/book` resync after a simulated disconnect and after `> 30 s` silence, and turns a `/book` 404 into `Status(Closed)` with no retry.
  - **Kalshi:** builds valid Ed25519 (default) and RSA-PSS signed handshake headers (signatures verified with the public keys in the test), and applies `on_throttled(None)` backoff from `50 ms` on HTTP 429 with no `Retry-After`. Secrets never appear in `Debug` output or logs.
  - **Perps normalizer:** keeps Hyperliquid's 5-significant-figure tick (`1.00` at BTC `78,000`, versus `0.10` on Binance), rejects off-tick prices, turns `1 h`/`8 h` funding into the exact `rate_8h` and `apr`, and normalizes `1000PEPEUSDT`, `kPEPE` and `1MBABYDOGEUSDT` to base units. Binance depth sync rejects a `pu` break and resyncs.
  - **Finnhub:** enforces the hard 50-symbol cap before any I/O, and never logs the BYOK token (checked by a captured `tracing` output test).
- [ ] The recorder test writes snapshot, delta, trade and perp-stats segments under `stream_partition_path(..)`, each with a schema equal to `StreamDataset::arrow_schema()` (§4.0.4). It verifies the journaled `.tmp` → `.parquet` rotation (§4.6.4), a compression ratio ≥ 3.0, a peak of the recorder's byte accounting ≤ `max_buffered_bytes` (32 MiB) and `dropped_events == 0` at 2,000 msgs/s sustained for 10 s. `reconstruct_book_from_segments` reproduces the exact L2 state, every delta row's `snapshot_id` equals the `received_at_ns` of its base snapshot, and a delta received before any snapshot is not written.
- [ ] **A3 — Seal and SHA-256** (§4.6.5). These tests use a test-only stepping `Clock` (an `AtomicI64`) and `flush()`:
  - A partition of date `D` keeps `_open.json` and has no manifest while `clock < start(D+1) + seal_grace`.
  - After the first flush at or past that instant, `_v0001.manifest.json` exists and `_open.json` does not.
  - Every listed segment's `sha256` equals a fresh SHA-256 of the file, `rows` and `bytes` equal the sums, and `verify_partition` returns `Ok`.
  - The same scripted input run in two temp roots produces byte-identical manifests.
  - The golden `fixtures/recorder/manifest_v1.json` round-trips byte-identically through `PartitionManifest`.
  - Flipping one byte of a listed segment makes `verify_partition` return `StreamError::Integrity`.
- [ ] **A3 — Late correction** (§4.6.5). After `D` is sealed, one `Trade` with `received_at_ns` inside `D` yields `_v0002.manifest.json`, where:
  - `supersedes == {version: 1, sha256: sha256(_v0001 bytes)}`;
  - `segments` lists version 1's segments plus exactly one new segment;
  - `rows == v1.rows + 1`.

  In the same test:
  - `_v0001.manifest.json` and every version-1 segment are byte-identical to their pre-correction bytes.
  - `partition_segments` returns version 2's list.
  - A late `Status(Live)` alone creates no version.
  - A late row for a dropped partition increments `late_discarded` and writes no file (a delta after a chain break is skipped first and not counted, A7.6 item 4).
- [ ] **A3 — Gap ledger** (§4.6.6). One scripted timeline yields exactly the expected set of `(instrument_key, start_ns, end_ns, reason)` gaps. The set contains each of the six `GapReason`s, and each one has the §4.6.6 `detail`. The same tests also show:
  - A quiet instrument that receives 10 s `Status(Live)` keepalives has no gap.
  - An uncovered piece of 999 ms is not recorded, and one of 1 s is.
  - No gap is recorded after `Status(Closed)` or after `unwatch`.
  - `stream_book_deltas` has a `no_base_snapshot` gap where `stream_trades` has none.
  - A gap that late rows and evidence later cover completely keeps its reason and gains `filled_at_ns` in the next version.
  - A recorder downtime spanning a whole date seals that date with 0 segments and one `collector_off` gap per watched instrument and dataset.
- [ ] **A3 — Crash safety** (§4.6.4). There are test-only (`#[cfg(test)]`) crash points:
  - after `.tmp` sync;
  - after the journal write;
  - after the segment rename;
  - after the ledger apply but before the journal delete;
  - after the manifest write but before the `_open.json` delete;
  - after the tombstone but before the segment delete.

  For each crash point, abandoning the writer and spawning a new recorder on the same root gives:
  - the expected `RecoveryReport` counters;
  - zero `*.tmp` files and zero journals;
  - row totals equal to the rows committed at or after the journal point, with no duplicates.

  In the before-journal case, the lost span becomes a `collector_off` gap at seal. A second `spawn` on a root whose lock is held returns `StreamError::Recorder`.
- [ ] **A3 — Retention and budget** (§4.6.7). These tests use fixture partitions over 5 dates:
  - **Age:** `book_deltas = Some(2)` drops exactly the older delta partitions with reason `"age"`.
  - **Budget:** a budget of 60 % of `bytes_on_disk` drops sealed partitions in the §4.6.7 order. The pass ends with `bytes_on_disk ≤ budget * 9 / 10` (or with nothing droppable left). It never touches `stream_trades` or open partitions, it leaves one `_dropped.json` per drop, and it keeps every manifest.
  - **Impossible budget:** with `disk_budget_bytes = 1`, `stats().over_budget` is `true`, later rows increment `budget_discarded` (except deltas skipped after a chain break, A7.6 item 4) and write no segment, and the paused span becomes `over_budget` gaps.
- [ ] **A3 — OHLCV roll-up** (§4.6.8):
  - The test vector gives exactly the tabled 60 s and 300 s bars, compared bit-for-bit as `f64`.
  - No bar exists at `T0+120 s` or `T0+180 s`.
  - `rollup_bars(bars_from_trades(v, 60)?, 300)? == bars_from_trades(v, 300)?`.
  - The liquidation row and the duplicate `trade_id "4"` are excluded.
  - An `interval_secs` of 0 or 90 returns `StreamError::Recorder`.
- [ ] **A6 — Kalshi is never recorded** (§4.6.2, A6.4). Tests in `recorder/tests.rs` prove that:
  - `watch` and `unwatch` on a Kalshi book and trade topic return `StreamError::Recorder(m)` with `m == KALSHI_NEVER_RECORDED`, and the message holds no Kalshi key;
  - Kalshi snapshots, deltas, trades and `Status` envelopes published through `RecordingPublisher` all reach `inner`, and the recorder records none of them. `dropped_events` stays 0. An envelope with a Polymarket topic and `source_provider = kalshi` is refused too;
  - a recorder fed the same Polymarket script twice, once with the Kalshi traffic above interleaved (watch, publish, flush, seal and shutdown), leaves two byte-identical trees under `parquet_root` (the same relative paths with the same bytes). No path contains `venue=kalshi`, and no file contains the Kalshi instrument key. Zero Kalshi bytes reach disk;
  - the defensive guards hold on their own:
    - `Writer::watch` and `Writer::ingest` with a Kalshi key or envelope change nothing;
    - `PartKey::dir` for `venue=kalshi` returns the A6.3 error and creates no directory;
    - `never_recorded` ignores ASCII case;
    - `RecorderHandle::record`, on a writer stopped by a crash point (so `try_send` fails), leaves `dropped_events == 0` for Kalshi envelopes, while a Polymarket envelope on the same closed channel counts one drop;
  - recovery handles restored Kalshi spans and leftover partitions:
    - Kalshi spans restored from `state.json` are dropped, matched by venue, by `instrument_key` venue, and in upper case. `state.json` holds none right after `spawn`, before any flush;
    - nothing is written under a pre-existing `venue=kalshi` partition. Its `*.tmp` files are removed, and its other files stay byte-identical;
  - a Polymarket journal whose `state` holds Kalshi spans is replayed, and `state.json` holds no Kalshi key, both after `spawn` and after shutdown;
  - a pending journal naming a `kalshi` partition makes `spawn` return `StreamError::Recorder(m)`, with `m` equal to `KALSHI_NEVER_RECORDED` + `": pending journal "` + the journal's relative path, and leaves every file untouched;
  - leftover `venue=kalshi` partitions (one of them upper case) give exactly one `WARN` line, with the count and the fixed remediation message and no venue or key. Their bytes are not counted in `bytes_on_disk`, and they are not purged;
  - `recorder/writer.rs` and every recorder write path contain no `"kalshi"` literal, and `tick_rule_of` has no Kalshi arm.
- [ ] **A7 — Chain breaks and the empty-book marker** (§4.6.2, §4.6.6, §4.6.9; A7.5). Tests in `recorder/tests.rs` prove that:
  - after a full channel between a recorded snapshot and later deltas, no recorded delta carries the pre-drop `snapshot_id`, deltas are skipped until the next snapshot, the sealed `stream_book_deltas` ledger shows a `recorder_dropped` gap followed by a `no_base_snapshot` gap that ends at that snapshot, `chain_breaks` counts each instrument with a running chain, and replay returns the pre-drop book inside the span and the new book after it;
  - a delta discarded over budget and a snapshot discarded for a dropped partition each break only their own instrument;
  - a lost trade breaks nothing, and an instrument with no running chain is not counted;
  - a channel drop clears every instrument with a running chain, including one that sent nothing in the backlog around the drop; a snapshot queued before the drop does not restart the chain for deltas queued after it; a stale row discarded for a dropped partition keeps the coverage of deltas already recorded on the running chain; the widened `no_base_snapshot` gap runs from the break to the next recorded snapshot of each instrument, and delta coverage excludes it;
  - an empty snapshot writes exactly one marker row (`side 0`, `level 65535`, `price 0.0`, `size 0.0`) and replays to an empty book, not to the older non-empty book, even with no later delta, a snapshot with levels writes no marker, and an empty snapshot followed by deltas replays to those deltas' levels.
- [ ] `stream::perf::frame_parse_p95_under_20us` passes in release mode. Production code has zero `.unwrap()`, `.expect()`, `println!` or `dbg!`, and holds no lock across `.await`.
- [ ] Every command in Section 6 exits with code `0`, and the literal outputs are recorded in `.sentinel/handoff.json`.
- [ ] `git diff --name-only origin/main...HEAD` lists **ONLY** files under `crates/sentinel-providers/src/stream/**`, and `Cargo.lock` is unchanged.
- [ ] `git diff -w --name-only origin/main...HEAD` lists exactly the same files as `git diff --name-only origin/main...HEAD`, so no file is changed by whitespace or formatting only.

**Stage-gate process checks** (verified online by the Architect and the human owner; not implementer acceptance criteria): the work is pushed on `feat/spec-0007-realtime-streaming-providers` with a draft PR open from the first commit, PR CI is green before review, and the review was done on the PR diff by a clean-context reviewer.

## 8. Open Questions (human owner)

Owner questions for this Spec. An open question keeps its default until the owner decides; a decided one says so and names the amendment that carries it out. The full analysis, with code references, stays in the amendment block named in the entry; this section is the index. Both questions came from issue #29, which the owner closed on 2026-12-09, so this section is now where they are tracked.

- **Q1 — Replay across a recorder loss chains deltas to the wrong snapshot.** *(Issue #29 item r6; full analysis in Amendment A4, note N1.)*
  - **The gap.** The recorder stamps each delta row with the `snapshot_id` of the newest *recorded* snapshot. A snapshot lost to the recorder (channel full, over budget, a dropped late partition) leaves the old id in place, so later deltas chain to the pre-loss base. `reconstruct_book_from_segments` reads segments only, never the ledger. It can therefore apply post-loss deltas to the pre-loss base and return a mis-chained, possibly crossed book. Coverage is not affected, because loss spans are subtracted at seal; replay is.
  - **Options.**
    - (A) Clear `snapshot_id` after any recorder loss (for every instrument on a channel drop, because that mark is global). Later deltas are skipped and a `no_base_snapshot`-style gap runs until the next recorded snapshot, so replay returns the stale pre-loss book. This needs the §4.6.6 `no_base_snapshot` row widened beyond "watch start to first snapshot".
    - (B) Keep the writer, and amend §4.6.9 and SPEC-0003 SA-5 so replay takes the ledger or partition and refuses to rebuild across a `recorder_dropped`, `over_budget` or `no_base_snapshot` gap. This changes the frozen replay API (SPEC-0003 SA-5, SPEC-0011 A2).
    - (C) Documentation only: readers consult the gaps before trusting a rebuilt book.
  - *Recommendation:* A plus C, or B if the owner accepts the SA-5 API change. A alone turns a mis-chained book into a stale but consistent one; only B prevents a silent wrong answer.
  - *Until decided:* C. The caveat is in the doc comment on the writer's `snapshot_id` field (`recorder/writer.rs`).
  - **Decided (owner, 2026-12-09):** go with the recommendation, A plus C. B is not taken, because the frozen SA-5 replay API stays as it is. A recorder loss now breaks the chain (Amendment A7.1), and the doc comments and §4.6.9 keep the reader rule (A7.2).
- **Q2 — An empty book cannot be represented in `stream_book_snapshots`.** *(Issue #29 item r12; full analysis in Amendment A4, note N2; the decision also needs SPEC-0011 and SPEC-0003 SA-5.)*
  - **The gap.** The frozen schema has one row per level, so an empty `BookSnapshot`, for example a Polymarket book near resolution, writes no rows. If no later delta references that snapshot, replay falls back to the older non-empty snapshot and returns a stale book instead of an empty one. Live data is not affected.
  - **Options.** (a) A marker row inside the frozen columns (for example `level = u16::MAX`, `size = 0.0`) that replay and SA-5 readers treat as "book is empty". (b) A SPEC-0011 schema amendment: an explicit marker, or segment key-value metadata listing empty snapshot ids. (c) Accept and document.
  - *Recommendation:* (a) if SA-5 can adopt the marker convention, otherwise (c).
  - *Until decided:* (c). The limitation is documented on `reconstruct_book_from_segments` (`recorder/segment.rs`).
  - **Decided (owner, 2026-12-09):** go with the recommendation, (a). Its condition holds, because SA-5 is not implemented yet and the §4.6.9 reader rules already bind it. An empty snapshot writes one marker row (Amendment A7.3).
