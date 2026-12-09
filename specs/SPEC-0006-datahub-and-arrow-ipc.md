# SPEC-0006: Single DataHub Pub/Sub, Tick-Coalescing Ring Buffer, tauri-specta Typed IPC & Apache Arrow IPC Bridge

- **Spec ID:** `SPEC-0006`
- **Status:** `Draft`
- **Execution Wave:** `Wave 3 (Parallel — 2 Agents: SPEC-0006 ∥ SPEC-0007, after the sequential SPEC-0011 kickoff)`
- **Model Routing (Implementer):** `Claude Opus 5.5 (high effort)` *(or `Antigravity Gemini 4 Neon`)*
- **Model Routing (Reviewer):** `Antigravity Gemini 4 Neon (clean context)` *(or `Claude Opus 5.5 (high effort)`, clean context, never the implementing session)*
- **Depends On:** `SPEC-0001`, `SPEC-0002`, `SPEC-0003`, `SPEC-0005` *(A2 frozen contracts)*, `SPEC-0011` *(merged first: SQuant crate `sentinel-squant`, core `FreshnessPolicy`/`TopicPolicy::for_topic`, venue topics, payloads, `MarketTickEnvelope::validate`, `AnalyticalBatch` builders, `DataHubSink`, `ParsedCommand::invoked_code`, desktop identity hook; see Amendments A1 and A2)*
- **Target Subsystem(s):** `apps/desktop/src-tauri`, `apps/desktop/src/ipc`
- **Branch / Worktree Convention:** `feat/spec-0006-datahub-and-arrow-ipc` (branched from `main` **after** SPEC-0011 is merged)
- **Architectural References:** `docs/architecture/01-data-architecture-and-sources.md`, `docs/architecture/02-engineering-governance-and-ui.md`, `apps/desktop/AGENTS.md`

> **Amendment A1 (2026-12-07, Architect — Wave 3 pre-flight):** audit of this Spec against what is merged on `main` (SPEC-0001…0005). The body below is corrected in place; this block lists every change and why.
> - **Routing:** implementer and reviewer are Claude Opus 5.5 (high effort) or Antigravity Gemini 4 Neon. The reviewer always works in a clean context.
> - **SQuant crate:** the quantitative module crate is `sentinel-squant`. SPEC-0011 performs the rename, including the `apps/desktop/src-tauri` dependency, `lib.rs` (`sentinel_squant::CRATE_ID`) and the `health_snapshot` test literal, so this Spec starts from those names.
> - **Boundary (whole subtree):** this Spec owns all of `apps/desktop/src-tauri/**`, not a file list. That includes `capabilities/**` and the generated `gen/schemas/**`; Tauri regenerates those when a capability changes. `icons/**` and the `build.rs` icon synthesis stay byte-identical.
> - **`Cargo.lock` is owned by this Spec in Wave 3.** CI runs `cargo clippy/test --locked` on every PR (SPEC-0001 A3), so a branch that adds dependencies without the lockfile cannot go green. SPEC-0007 cannot edit any `Cargo.toml`, so it never changes the lockfile and the two boundaries stay disjoint. The lockfile diff MUST contain only entries caused by `apps/desktop/src-tauri/Cargo.toml`. The old "do not commit `Cargo.lock`" note is withdrawn for this Spec; `docs/progress.*` are still never committed.
> - **Dependencies:**
>   - *Versions.* `tauri-specta` and `specta` are pinned at `=2.0.0-rc.25`; tauri-specta pins specta exactly. `specta-typescript` is `0.0.12`. Arrow is `arrow-array`/`arrow-ipc`/`arrow-schema` `60.2.0`, the same major as core and storage; a second Arrow major is forbidden. Time is `jiff` 1.x, the only date-time crate (SPEC-0002 A2). The `reqwest` 0.12 rustls/ring/native-roots configuration (SPEC-0004 A2) is irrelevant here, because the desktop links **no** HTTP client.
>   - *No specta time features:* specta enables only `derive` (its `jiff` feature targets jiff 0.2, not 1.x). Every timestamp crosses IPC as an RFC 3339 UTC `String`.
>   - *No 64-bit integers in typed DTOs:* specta-typescript's default `BigIntExportBehavior::Fail` rejects `i64`/`u64`/`usize`. Ids are `u32`; nanosecond bounds are decimal `String`s, matching the A2 `bigint` fields, because `JSON.stringify` cannot serialize a JS `bigint`. The existing `BootHealth.commands_total: usize` becomes `u32`.
>   - *Inline versions:* the root `Cargo.toml` is protected, so versions are declared inline in `src-tauri/Cargo.toml`.
> - **Producers and S1 (critical finding):** `apps/desktop` may never link `sentinel-providers`, so no vendor producer (SPEC-0004/0007) can run inside the desktop process. `sentinel_core::DataHubPublisher` uses `impl Future` return types, so it is **not dyn-compatible**: a composition root cannot hold `Arc<dyn DataHubPublisher>`.
>   - *This Spec therefore ships:* the in-process `DataHubBroker`, which implements both core traits; a clonable `BrokerPublisher` seam that also implements the object-safe `sentinel_core::DataHubSink` (SPEC-0011 §4.4.3); and a deterministic `LoopbackProducer` for tests, benches and dev.
>   - *Live vendor feeds* reach the desktop only through the future out-of-process host / composition root ("gap G1", SPEC-0011 §3; also cited by SPEC-0012/0018). That host needs a human ADR (new top-level path) and is out of scope here.
>   - *SPEC-0004 A1 correction:* its wording that "the desktop composition root (SPEC-0006) bridges vault secrets" into providers is superseded. SPEC-0006 never hands secrets to any provider; that bridge belongs to gap G1.
> - **Freshness reconciliation (D5):** core `FreshnessBadge::from_age` (`A` < 60 s, `L` ≤ 20 min, else `S`) is **age** semantics. The ">30 s" rule (`crates/sentinel-providers/AGENTS.md` §3, SPEC-0007 §4.1, SPEC-0014 §4.4) is **stream-silence** semantics. They are not one global threshold.
>   - SPEC-0011 adds the per-topic `FreshnessPolicy` (age thresholds + optional `silence_stale_after`, + `is_eod`) inside `TopicPolicy`, and the default table `TopicPolicy::for_topic`.
>   - The watchdog (§4.2.4) applies the policy and never hard-codes thresholds.
>   - `from_age` and the TS `classifyFreshness` (60 s / 20 min) stay unchanged and consistent.
> - **Topics and payloads (as delivered by SPEC-0011; see A2):**
>   - *Topics:* `DataHubTopic` has 11 forms (SPEC-0011 §4.4.2), including `news:stream:<CHANNEL>` and the venue-keyed `prediction:{book,trade}:<venue>:<symbol>` / `perp:{book,trade,stats}:<venue>:<symbol>`. Rings are keyed by `DataHubTopic` alone; the old `(DataHubTopic, Figi)` key was wrong.
>   - *Payloads:* `MarketTickPayload` (`#[non_exhaustive]`) is `Quote`, `BookDelta`, `BookSnapshot`, `Trade`, `PerpStats`, `Status` (SPEC-0011 §4.4.3). This Spec encodes each kind with its core canonical Arrow schema and `AnalyticalBatch` builder (SPEC-0011 §4.4.5).
>   - *Crate-root exports:* `SubscriptionId`, `MarketId`, `NewsChannel`, `BookSide`, `ARROW_ONLY_ROW_THRESHOLD` and every new type are re-exported from `sentinel_core` (SPEC-0011 §4.4.11).
> - **Storage API reality:**
>   - *Layouts:* `StateStore::workspace_layout(name, LayoutProfile)` takes a `LayoutProfile` (`16:9`/`32:9`), not a bare `profile_name`, so the layout commands gain a `profile` argument.
>   - *BYOK metadata:* `Vault::list_secret_metadata` requires an **unlocked** `Vault`, and Wave 3 has no unlock flow, so `list_byok_metadata` returns `IpcError::VaultLocked` until a vault is present.
>   - *Corporate actions:* storage has **no corporate-action reader** yet, so `fetch_ohlcv_arrow` fully supports `Raw` and returns `IpcError::AdjustmentUnavailable` for `SplitAdjusted`/`TotalReturn` until a storage amendment adds `AnalyticalStore::query_corporate_actions` (§4.4).
>   - *Reuse:* `sentinel_storage::export_batch_to_arrow_ipc` already exists; reuse it for query results.
> - **Binary transport:**
>   - *Encoding:* the frozen `ArrowQueryRequest` union (SPEC-0005 A2) travels as camelCase argument structs with `startNs`/`endNs` as decimal strings.
>   - *Return path:* the analytical commands return `tauri::ipc::Response`, and live frames use `tauri::ipc::Channel<InvokeResponseBody>` with the frozen `SNF1` frame (§4.2.5).
>   - *Dropped:* the `sentinel-arrow://` custom-protocol option is removed, so the CSP is unchanged (`ipc:` is already allowed).
>   - *Not in bindings:* binary commands are kept out of tauri-specta's `collect_commands!`, and their argument DTOs are exported with `.typ::<T>()` (§4.3).
> - **TS plug-in surface (A2 + identity hook):**
>   - *Exact export:* `src/ipc/index.ts` exports exactly `createDataHubClient(): DataHubClient`, plus the optional `resolveIdentity: ResolveIdentityFn` (§4.5).
>   - *Bootstrap discovery:* the shapes `IdentityQuery`, `CanonicalIdentity` and `ResolveIdentityFn` (frozen in `registry/contracts.ts`), discovery in `registry/bootstrap.ts`, and the no-undo resolution path in `shell/**` are **SPEC-0011 desktop edits**. This Spec never touches `src/registry/**` or `src/shell/**`.
>   - *No undo entry:* resolving an identity MUST NOT create an undo entry (SPEC-0005 reviewer follow-up).
>   - *Outside Tauri:* `createDataHubClient()` throws when the Tauri runtime is absent (`isTauri() === false`). `bootstrap.ts` then falls back to the mock, as in plain `vite dev` and vitest/jsdom, so the existing `src/__tests__/**` keep passing unchanged.
> - **Benchmark feasibility:** the end-to-end Rust → WebView → TS path cannot run in headless CI. The `< 8.33 ms` gate is therefore split into three parts:
>   - a Criterion Rust gate covering encode + decode + fidelity;
>   - an in-process `tauri::test` mock-runtime IPC round trip, with fidelity gated and timing recorded;
>   - a vitest zero-copy adapter test.
>
>   A real WebView measurement is a local, recorded, non-gating handoff item (§5). TS-side Arrow **decoding** is not part of this Spec: there is no `apache-arrow` npm dependency and `package.json` is protected. Perspective (SPEC-0008) consumes raw Arrow IPC.
> - **GitHub process (human owner, 2026-12-07):** see §2 "Worktree, Branch & PR Hygiene".
>
> **Amendment A2 (2026-12-07, Architect — sync with SPEC-0011 as specified):** the body is corrected in place.
> - §4.2.1 accepts the 11 topic forms, and publish-time validation is `MarketTickEnvelope::validate()` plus the broker's stateful sequence check, keyed by `(topic, source_provider)` because producers stamp `sequence` per `(source_provider, topic)`.
> - §4.2.2 defines coalescing for all six payload kinds, uses the SPEC-0011 builders unconditionally, and emits one `SNF1` frame per payload kind per flush. `FrameHeaderDto` gains `kind` (§4.2.5) so the frame layer can tell a snapshot from a delta without inspecting the schema. The frozen `DataHubClient.subscribeTopic` callback `(buffer, meta: FreshnessMeta)` (SPEC-0005 A2) is unchanged; until a `contracts.ts` amendment exposes `kind`, a widget tells kinds apart by the Arrow schema of the buffer.
> - §4.2.4 defines `data_age` as the delivery delay of the last data payload and `silence` as the time since the last receipt of any envelope, `Status` included. A quiet but healthy venue therefore stays `A`, and staleness of a quiet stream is decided by silence alone (SPEC-0007 A2 keepalives).
> - `BrokerPublisher` implements `DataHubSink` unconditionally. `CommandResolutionDto` carries `invokedCode` (from `ParsedCommand::invoked_code`, SPEC-0011 §4.4.8). Adjusted OHLCV uses `AnalyticalBatch::to_ohlcv_bars`.
> - Process and CI checks moved out of §7 into a stage-gate list, so every §7 item is verifiable offline.
>
> **Amendment A3 (2026-12-08, Architect — D3 knowable instant of a bar; issue #27 item 9; follow-up milestone F-D3):** §4.4 steps 2–3 and the §7 `fetch_ohlcv_arrow` criterion are corrected in place. SPEC-0003 Amendment A2 carries the matching storage contract.
> - **Finding (audited against `main` @ `16d2d0b`).** A bar's `timestamp_ns` is a **label**, not the instant the bar became knowable, and `raw_ohlcv` stores no knowable instant. The step-2 clamp `end = min(end, as_of_ns)` therefore filters on the label, which leaks data that was not knowable at `as_of` (Rule D3, `/AGENTS.md` §4: "`known_at` must never be earlier than the moment the value became public"):
>   - *Intraday bars are open-stamped.* The recorder roll-up stamps the bucket start (`crates/sentinel-providers/src/stream/recorder/rollup.rs:26`, `:75`, `:89`; SPEC-0007 §4.6.8). brapi `5m` bars keep the vendor epoch (`src/brapi/mod.rs:609`). A 1-minute bar that opens at `as_of − 30 s` is returned with its final high, low, close and volume.
>   - *Daily bars are date-stamped at `00:00:00Z` of the trade date* (`official/b3_cotahist/parser.rs:50`, `global/eodhd/parse.rs:28`, `global/tiingo/mod.rs:379`; SPEC-0035 §4.2 convention, CS-35-13). The clamp returns the whole day's final bar to any `as_of` later in that UTC day, mid-session included.
>   - *The merged test asserts the leak.* `apps/desktop/src-tauri/tests/commands.rs:64-89` seeds 1-minute bars and, at `as_of = T0 + 50 min`, expects 51 rows: the bar that **opens** at `as_of` is returned with values that close at `T0 + 51 min`.
>   - *The storage join has no bar cutoff at all.* `query_ohlcv_with_macro_pit_arrow` applies the PIT guard to the macro side only; bars are bounded by `start_ns..=end_ns` alone (`crates/sentinel-storage/src/analytical/mod.rs:239-257`).
>   - *Reach today.* On the UI path the leak is real at the contract level: `fetch_ohlcv_arrow` (`apps/desktop/src-tauri/src/commands/storage.rs:123-137`) serves whatever storage holds. In practice it is latent: the only callers of `write_raw_ohlcv_parquet` are tests and benches, because no vendor producer runs in the desktop (A1, gap G1). No strategy path reads `raw_ohlcv` yet: SPEC-0015 is drafting and its §4.3 PIT column for `raw_ohlcv` ("bar close (market event)") names a column that does not exist. Producer-side guards are uneven. brapi `5m` treats the open as the visible instant (`src/brapi/mod.rs:626`), so a still-forming bar passes. The daily guards of brapi, EODHD, Tiingo and COTAHIST use the end of the **UTC** day (`src/brapi/mod.rs:627-631`, `global/eodhd/mod.rs:598-600`, `global/tiingo/mod.rs:380-382`, `official/b3_cotahist/mod.rs:327-328`), which is earlier than D3's date-only rule for every zone west of UTC. The recorder query filters trades by `received_at_ns <= as_of` (`stream/recorder/segment.rs:713-714`), so its bars hold only known trades, but the last bucket is partial and carries no flag.
> - **Decision.** A bar is visible at `as_of` iff `known_at_ns <= as_of_ns`, where `known_at_ns` is the bar's **knowable instant**, never its open or its label. `known_at_ns` is computed once, at write time, by one pure core function, and stored per row in `raw_ohlcv`:
>   - `sentinel_core::BarClock` is `Intraday { interval_secs: u32 }` or `Daily { exchange_tz: Option<jiff::tz::TimeZone> }`. `sentinel_core::bar_known_at_ns(bar: &RawOhlcvBar, clock: &BarClock) -> Result<i64, CoreError>` returns:
>     - **intraday:** `timestamp_ns + interval_secs × 10⁹`, the bar's end. `timestamp_ns` is the bar's **start**; a producer whose vendor stamps the end converts to the start first. `interval_secs = 0` or an overflow is an error.
>     - **daily:** `timestamp_ns` must be exactly `00:00:00Z` (a multiple of `86_400 × 10⁹`), otherwise an error, never a guess (SPEC-0035 §4.2). Let `D` be the UTC civil date of `timestamp_ns`, i.e. the exchange trade date. The result is the first instant of civil day `D + 1` in `exchange_tz` (DST-aware). With `None` it is `D + 1 12:00:00Z`, the D3 rule for an unknown zone. This is the D3 date-only rule (`/AGENTS.md` §4), with the same vectors as SPEC-0028 §4.4.7 and the same rule as SPEC-0035 §4.2 `bar_known_at`. It is deliberately not the session close: no v1 source publishes a close instant (SPEC-0035 Q11).
>   - **Invariant:** `known_at_ns > timestamp_ns` on every row. A bar's label is never visible before the bar exists, so the step-2 clamp stays valid as a pruning bound.
> - **Forming bars.** `raw_ohlcv` never holds a forming bar. `write_raw_ohlcv_parquet` takes the producer's `captured_at` (the instant the vendor response was fully received). If any row has `known_at_ns > captured_at`, the call fails with `StorageError::InvalidInput` and nothing is written. Consequence: a daily bar of trade date `D` is ingestible only from `bar_known_at(D)` on, for example from `D + 1 03:00Z` for B3. Outside storage, a forming bar may reach a **display** path only if all of these hold:
>   - it is computed solely from inputs received at or before `as_of`;
>   - it is visibly marked as forming;
>   - it is never persisted.
>
>   The SPEC-0008 `GIP`/`GIP5` live overlay meets this as specified. A forming bar never reaches a **strategy** path (SPEC-0015 queries, SPEC-0017 `Context`/`snapshot()`, BQuant jobs). There, "visible" always means `known_at_ns <= decision_ts` or `as_of`.
> - **Query rule.** `AnalyticalStore::query_raw_ohlcv_arrow` gains a required `as_of_ns: i64`, and its SQL adds `AND known_at_ns <= ?`. `query_ohlcv_with_macro_pit_arrow` filters bars by `known_at_ns <= query.as_of_date` as well. `start_ns`/`end_ns` stay bounds on the label `timestamp_ns`. The returned schema stays exactly `ohlcv_arrow_schema()`: six columns, 48 bytes per row. `known_at_ns` is a storage column; it is not on the wire, not in `RawOhlcvBar` and not in the §5 benches. A `raw_ohlcv` file without `known_at_ns` fails the query (fail closed); nothing infers a knowable instant from a label. No production file exists on `main`, so no migration is needed.
> - **Acceptance vectors (F-D3; all binding).** `T0 = 2026-03-02T14:00:00Z`. "Rows" means rows returned through `fetch_ohlcv_arrow` (`tauri::test`) and through `query_raw_ohlcv_arrow` directly.
>   - **V1, intraday bar straddling `as_of`.** 1-minute bars `k = 0..119` at `T0 + k min`, written with `Intraday { 60 }` and `captured_at = T0 + 3 h`, queried over `[T0, T0 + 119 min]`:
>     - `as_of = T0 + 50 min 30 s` returns 50 rows (`k = 0..49`). Bar 50 (`14:50`–`14:51`) is excluded.
>     - `as_of = T0 + 50 min` returns 50 rows, the last at `14:49:00Z`. Bar 49 is visible because `known_at == as_of` is inclusive. The bar that opens at `as_of` is excluded. This **replaces** the 51-row expectation of `tests/commands.rs:87`.
>     - `as_of = T0 + 50 min − 1 ns` returns 49 rows.
>   - **V2, daily bar on the date boundary.** A B3 bar for trade date `2026-03-02` (`timestamp_ns = 2026-03-02T00:00:00Z`, `Daily { America/Sao_Paulo }`) has `known_at = 2026-03-03T03:00:00Z`:
>     - It is excluded at `as_of` `2026-03-02T15:00:00Z` (mid-session; today's code returns it), `2026-03-02T21:30:00Z` (after the close, same evening), `2026-03-03T00:00:00Z` (midnight UTC, today's provider rule) and `2026-03-03T02:59:59.999999999Z`.
>     - It is included at `2026-03-03T03:00:00Z`.
>     - `bar_known_at_ns` unit vectors:
>       - `Daily { America/New_York }` gives `2026-03-06` → `2026-03-07T05:00:00Z` (EST) and `2026-03-09` → `2026-03-10T04:00:00Z` (EDT; DST began 2026-03-08).
>       - `Daily { America/Sao_Paulo }` gives `2024-03-28` → `2024-03-29T03:00:00Z` and `2018-02-10` → `2018-02-11T02:00:00Z` (BRST).
>       - `Daily { None }` gives `2026-03-02` → `2026-03-03T12:00:00Z`.
>       - A daily stamp `2026-03-02T13:00:00Z` (the brapi vendor epoch) is an error.
>   - **V3, last intraday bar of the session.** 5-minute bars `Intraday { 300 }` from `2026-03-02T13:00:00Z` to the last bar at `20:55:00Z`, written with `captured_at = 2026-03-02T22:00:00Z`:
>     - The last bar is excluded at `as_of = 20:59:59.999999999Z` and included at `21:00:00Z`.
>     - With `endNs = 2026-03-02T23:59:59Z` and `as_of = 20:58:00Z`, the last row returned is the `20:50:00Z` bar.
>   - **V4, a forming bar is never stored.** Writing the `20:55:00Z` bar of V3 with `captured_at = 20:57:00Z` fails with `StorageError::InvalidInput`, and the partition's file set is unchanged. Writing the V2 daily bar with `captured_at = 2026-03-03T00:30:00Z` fails the same way.
>   - **V5, the join path.** `query_ohlcv_with_macro_pit_arrow` over `[2026-03-02T00:00Z, 2026-03-02T00:00Z]` with `as_of_date = 2026-03-02T15:00:00Z` returns 0 rows when the only bar is the V2 bar.
>   - **V6, legacy file.** A `raw_ohlcv` Parquet file written without `known_at_ns` makes `query_raw_ohlcv_arrow` return an error, never rows.
>   - **V7, wire schema.** Every `fetch_ohlcv_arrow` response decodes to exactly `ohlcv_arrow_schema()`, and the §5.1 bench numbers stay in force unchanged.
> - **Implementation: follow-up milestone F-D3** (closes issue #27 item 9).
>   - *Branch and routing:* `fix/spec-0006-d3-bar-known-at`, from `main`. Implementer Claude Opus 5.5 (high effort); reviewer in a clean context (A1 routing).
>   - *Closed boundary:*
>     - `crates/sentinel-core/src/ohlcv.rs` (`BarClock`, `bar_known_at_ns`, unit vectors) and the one re-export line next to `pub use ohlcv::RawOhlcvBar;` in `crates/sentinel-core/src/lib.rs`;
>     - `crates/sentinel-storage/src/analytical/{mod.rs,partitions.rs}`, `crates/sentinel-storage/tests/analytical.rs` and the call sites in `crates/sentinel-storage/benches/storage_bench.rs`;
>     - `apps/desktop/src-tauri/src/commands/storage.rs`, `apps/desktop/src-tauri/tests/{commands.rs,common/app.rs}`.
>   - *No new dependency.* Nothing else changes, and no provider file is touched.
>   - *Ordering:*
>     - F-D3 must merge before any production `raw_ohlcv` writer (the gap-G1 host), before any panel that reads historical bars (SPEC-0008 `G`/`GIP`, SPEC-0020 M2), and before SPEC-0015/0017 read `raw_ohlcv`.
>     - SPEC-0027 (planned) owns `crates/sentinel-storage/src/**`. F-D3 is a serialization point inside `src/analytical/**`, handled like SPEC-0027 A1's `src/lib.rs` rule: whichever branch merges second rebases and keeps the other's hunks.
>     - The stage gate is the usual one: `cargo fmt/clippy/test --locked` on the touched crates, with literal outputs in the handoff.
> - **Cross-spec requests (not blocking F-D3; the storage filter is authoritative):**
>   - **X-06-A3-1, brapi owner (SPEC-0004 line, together with CS-35-13).** The `5m` visibility guard must use the bar end (`ts + 300 s`), not the open (`src/brapi/mod.rs:626`). Daily bars must be stamped at `00:00Z` of the `America/Sao_Paulo` trade date and written with `Daily { America/Sao_Paulo }`. **Still open on `main` @ `441e81f`; scheduled as Amendment A4 milestone F-BR.**
>   - **X-06-A3-2, SPEC-0010 follow-up and SPEC-0028 M2 (§4.4.7).** Align the EODHD, Tiingo and COTAHIST daily guards (end of UTC day) with the date-only rule in the exchange zone. Until then, a provider may return a bar that storage will not show until the D3 instant. That is safe, but inconsistent.
>   - **X-06-A3-3, SPEC-0015 (with CS-35-10).** The §4.3 PIT column of `raw_ohlcv` becomes `known_at_ns` (Int64 ns, this amendment) instead of "bar close (market event)".
>   - **X-06-A3-4, SPEC-0007 owner.** `trade_bars_from_segments` (`stream/recorder/segment.rs:688-736`) returns a last bucket whose end is after `as_of_received_ns`, and the bucket is not flagged. Either drop it or add a completeness flag. Until then, a strategy consumer drops any `TradeBar` with `timestamp_ns + interval_secs × 10⁹ > as_of_received_ns`.
>   - SPEC-0017 needs no change: its fill rule "first bar with `timestamp > decision_ts`" uses the label, which is the correct fill clock, and its visibility rule `known_at <= decision_ts` now has a stored column. SPEC-0024 §4.4.1 ("bar close ≤ as_of") and SPEC-0035 §4.2 (daily `bar_known_at`) already agree with this rule.
> - **Out of scope:** vendor revisions of an already-stored bar (raw OHLCV stays non-bitemporal, D3), an `interval` column in `raw_ohlcv` (SPEC-0035 CS-35-13 allows one but does not require it), and any `contracts.ts` change, since the wire schema is unchanged.
>
> **Amendment A4 (2026-12-08, Architect — the desktop host bridge, reserved by SPEC-0026 §2 and §4.8 item 4; includes X-06-A3-1 as milestone F-BR; audited against `main` @ `441e81f`):** the §3 "vault unlock" bullet, the §4.1 dependency list and the §4.3 command list and `IpcError` table are corrected in place; this block owns the contract, the milestones and the tests.
> - **Numbering.** SPEC-0026 reserved A4 for this bridge, and this block uses it. A3 is F-D3, A5 is the issue #27 amendment, and A6 is PA-1 (the "base wanted" signal, merged), with its sub-item A6.1 (the desktop base-request pump; text merged in PR #74, code in PR #76). SPEC-0025 CS-4 never becomes a SPEC-0006 amendment: SPEC-0025 applies it in its own desktop hunks (SPEC-0025 §2 and §4.8, corrected 2026-12-08). **This supersedes** the A5 "Numbering" sentence ("CS-4 takes the next free number when it lands") and any equal sentence in A6. `docs/ledger.json` R9 still records the older plan, and its text needs an Architect ledger update.
> - **Why.** S1 keeps every vendor producer and HTTP client out of this process (A1). The only way real data reaches a panel is through the out-of-process host (SPEC-0026, ADR-0001), so the desktop needs these parts:
>   - a supervisor for the host process;
>   - an authenticated `SHP1` client;
>   - a typed command that asks the host to sync a ticker on demand;
>   - a path from the host's result to the panel.
>
>   Today none of them exists, and the vault the desktop holds is always `None` (`state.rs:37-38`).
> - **Sign-off dependency (satisfied 2026-12-09).** SPEC-0006 A4.1 to SPEC-0006 A4.5 depended on SPEC-0026 A2 (then Proposed Amendment PA-2) and ADR-0001. The owner approved both on 2026-12-09, so only the technical pre-flights in the table below remain. F-BR never depended on them.
> - **Errata from issue #90 (2026-12-09, Architect; corrected in place in this block; no new milestone).** These were found in the final verification of PR #68. The first item was a must-fix before the A4.3 restore work branches.
>   - **Mid-restore crash (must-fix).** In the A4.3 restart-required restore, `setup` now reconciles an interrupted restore before `StorageHandles::open`, at every start, through SPEC-0027 `reconcile_restore`. It rolls back or completes the restore idempotently and deletes the `.inflight` marker only after that succeeded. If reconciliation fails, storage is not opened and the host is not spawned. The marker nonce is now the restore id that names the aside folder.
>   - **Smaller items.** These are an exclusive `pending-restore.lock`, so a second instance never handles a marker; the expiry flow (the marker is kept and asked about at each start, and Restore rewrites it); a successful swap reported as completed; and `<data_root>` syncs after the marker renames.
>   - **Code `QUOTA_RESET_REFUSED`.** It is added to the A4.1.4 pass-through list for the corrected `reset_quota_ledger` (SPEC-0026 A2 §0.5.5).
> - **Implementation corrections (2026-12-09, PR #118: A4.1 and A4.2 in one PR, authorised by the owner).** Corrected in place where the text is binding; listed here once.
>   - **One PR, plus a minimal KEYS panel (A4-Q1 overruled for v0.1 by the owner).** A4.1 and A4.2 ship together on `feat/spec-0006-a4-host-bridge-keys`. The owner's v0.1 plan places a minimal `KEYS` panel in the same PR: `apps/desktop/src/widgets/keys/**` (its own widget pack, no shared file edited) shows host and vault state, unlocks the vault by passphrase, and lists the v0.1 providers (`brapi`, `tiingo`) with "key set / not set" from metadata only, a write-only key field (cleared after every submit) and a delete action. Labels are neutral market names (SPEC-0020: no brand names). SOURCES, backup and restore stay in A4.3.
>   - **`OhlcvSyncArgs.exchange` is `Option<String>`**, so the "no exchange" case of A4.2.1 is representable and refused with `InvalidArgument { field: "exchange" }` before any host call.
>   - **Lockfile.** tokio's `process` feature adds `signal-hook-registry` (MIT/Apache-2.0, Unix-only) to `Cargo.lock`; the A4.1.5 sentence "all are already in `Cargo.lock`" was wrong for that one crate. `cargo deny check` passes.
>   - **The A4.2.4 identity port is included.** `host::identity::HostIdentityPort` maps `IdentityLookup` to `IdentityLookupDto` (an `ExchangeToken::Unknown` qualifier answers `NotFound` with no host call, as SPEC-0025 step 3 does) and `IdentityResolutionDto` back to `IdentityResolution`. A resolved reply is rebuilt through `ResolvedIdentity::new`, so the canonical-FIGI rule and the deterministic-evidence rule are re-checked on the desktop. Any identifier, evidence or `known_at` that does not parse gives `Unavailable { Upstream }`, never an identity (D1). The 2.5 s timeout gives `Unavailable { Timeout }`; no host or a host error gives `Unavailable { Upstream }`. `HostHandle::set_on_first_ready` attaches the port through `attach_identity_port` exactly once, after the first successful handshake; the port holds the `HostHandle`, so it follows restarts.
>   - **Supervisor test.** `supervisor_spawn_contract` is `tests/host_supervisor.rs` (`harness = false`, `required-features = ["test-support"]`): the binary re-executes itself as the fake host. It runs the real-time scenarios (argv, stdin token, closed stdin, exit 2, five crashes with the real backoff then `host_restart()`, exit 3 then ready, an unreachable host never killed, a missing binary, exit bounded at 3 s). The paused-clock bounds (the 20 s exit-3 budget, the 60 s breaker window and health reset, unreachable retries never advancing the breaker) are unit tests of the pure `host::policy::RestartPolicy`. The socket-path and symlink cases are unit tests of `host::endpoint` (Unix only).
>   - **Visibility test** writes through `ParquetWriter::new` (test code, `allow(clippy::disallowed_methods)` under `tests/`).
>   - **X-06-A4-3 scope.** `G` (daily history) and the DES price card (1-year daily range) trigger the sync once per mount, outside demo mode, and re-read through `fetch_ohlcv_arrow` on `completed` or `fresh`. A symbol change remounts the widget. `GIP`/`GIP5` read intraday bars, which M1 does not ingest, and QM reads C1 reference datasets, not `raw_ohlcv`, so neither triggers a sync. A failed sync becomes a typed empty state only when no stored bar is drawn.
>   - **`list_byok_metadata`** reads a vault attached to `AppState` by a test directly; production never attaches one (gate `DESKTOP_NO_VAULT_OPEN_OK`).
> - **Milestones** (each a PR on its own `feat/spec-0006-a4-*` branch inside §2, except F-BR):
>
>   | Milestone | Content | Pre-flight (hard) |
>   | --- | --- | --- |
>   | **F-BR** | X-06-A3-1: brapi daily stamp and visibility guards | none; may start now |
>   | **SPEC-0006 A4.1** | Supervisor, `SHP1` client, host status, vault and provider-opt-in commands, profile pass-through | SPEC-0026 A2 and ADR-0001 sign-off (done 2026-12-09); SPEC-0026 M1.0 merged (the complete `sentinel_core::shp1` codec, built around the SPEC-0026 A1.1 (text PR #74 and code PR #75, both merged; owner approval 2026-12-08/09, recorded in `docs/ledger.json`) items); SPEC-0027 with A2 and A3 merged |
>   | **SPEC-0006 A4.2** | `request_ohlcv_sync`, the result path, DuckDB visibility, the single-writer gates, the identity port | SPEC-0026 A2 and ADR-0001 sign-off (done 2026-12-09); SPEC-0006 A4.1 merged; SPEC-0026 M1 merged; SPEC-0003 A3.1 merged. The identity step also needs the SPEC-0025 desktop hunks (`attach_identity_port`); without them, that step moves to a follow-up PR that must merge before the SPEC-0026 A2 §0.9 chart gate |
>   | **SPEC-0006 A4.3** | XS-27-1b (keyring unlock, refusal mapping, backup and GC scheduling, the restart-required restore flow), the TS wrappers for a KEYS/SOURCES UI | SPEC-0026 A2 and ADR-0001 sign-off (done 2026-12-09); SPEC-0006 A4.1 merged |
>   | **SPEC-0006 A4.4** | Release sidecar bundling of `sentinel-host` | SPEC-0026 A2 and ADR-0001 sign-off (done 2026-12-09); SPEC-0006 A4.1 merged; a release-packaging owner for the copy step (cross-spec need X-06-A4-2) |
>   | **SPEC-0006 A4.5** | Live bridge: `HostDataHubBridge` into `BrokerPublisher`, demand forwarding, subscription replay, and the real `BaseRequestSink` for the A6 base-wanted drain (SPEC-0026 §4.8 item 4) | SPEC-0026 A2 and ADR-0001 sign-off (done 2026-12-09); SPEC-0026 M2 merged |
>
> - **F-BR — brapi daily stamp (X-06-A3-1; also satisfies CS-35-13 for brapi).**
>   - *Owner and branch.* The brapi line (SPEC-0004 and its P-01 follow-ups, per SPEC-0028 §2), branch `fix/spec-0004-brapi-daily-stamp`. Implementer: Claude Sonnet 5.5 or Opus 5.5; reviewer in a clean context.
>   - *Closed boundary.*
>     - The bar loop of `Brapi::parse_bundle` in `crates/sentinel-providers/src/brapi/mod.rs`: the `ts_ns` stamp, the `bar_day` used for share-step reconstruction, and the `visible_ns` guard and its `if` (the bar loop, `:610-650` on `main`). The `approvedOn` → `known_at` mapping stays SPEC-0028 M2's exception and is not touched.
>     - A new `crates/sentinel-providers/tests/brapi_daily_stamp.rs`.
>     - Expected-value hunks in `tests/brapi_contract.rs` and `tests/brapi_raw_rate.rs` that assert a daily vendor-epoch timestamp, if any.
>     - Fixtures stay byte-identical: their synthetic vendor epochs are the input.
>     - No new dependency, because `sentinel_core::bar_known_at_ns` and `BarClock` are already on `main`.
>   - *Rules.*
>     - **Day1 stamp:** `timestamp_ns` = `00:00:00Z` of the civil date, in `America/Sao_Paulo`, of the vendor epoch. `bar_day` is taken from that label.
>     - **Day1 epoch guard.**
>       - **Binding (fail closed):** `parse_bundle` refuses the payload with `ProviderError::Parse` if any daily vendor epoch has a UTC civil date that differs from its São Paulo civil date. This rules out a UTC-midnight epoch mapping to the previous São Paulo day (a Sunday label with a one-day look-ahead `known_at`).
>       - **Observed wall-clock times (warning only):** a São Paulo wall-clock time outside `{00:00, 10:00}` (DST-aware, through `jiff`) is logged once per payload and counted in `brapi_unusual_daily_epoch`, and the bar is kept. It becomes binding only once a real-payload fixture backs the set, through an amendment.
>     - **Basis counts kept bars only.** `reconstructed` (and so `BrapiOutput.bar_basis`) is set only by bars that pass the visibility and window checks, so a dropped forming or out-of-window row without `raw*` fields never marks the output `ReconstructedFromAdjusted`. This matches the `BarBasis::VendorRaw` doc ("every kept bar").
>     - **Day1 visibility:** a bar is returned iff `bar_known_at_ns(bar, &BarClock::Daily { exchange_tz: Some(America/Sao_Paulo) }) <= as_of`.
>     - **Min5:** the label stays the vendor epoch (the bar start). A bar is returned iff `timestamp_ns + 300 s <= as_of`.
>     - Everything else in `parse_bundle` is unchanged.
>   - *Vectors (binding).*
>     - Epochs `2026-03-02T13:00:00Z` and `2026-03-02T03:00:00Z` both give the label `2026-03-02T00:00:00Z`. Epoch `2018-02-09T02:00:00Z` (00:00 BRST on a Friday) gives `2018-02-09T00:00:00Z`.
>     - Epoch `2026-03-02T00:00:00Z` (21:00 BRT on 2026-03-01) is refused with a parse error. Epoch `2026-03-02T15:30:00Z` (12:30 BRT) is kept with label `2026-03-02T00:00:00Z` and counted once in `brapi_unusual_daily_epoch`.
>     - A payload whose only row without `raw*` fields is a forming bar (dropped by the visibility check) yields `bar_basis = VendorRaw`.
>     - The `2026-03-02` daily bar is absent at `as_of = 2026-03-03T02:59:59Z` and present at `2026-03-03T03:00:00Z`.
>     - A `5m` bar labelled `2026-03-02T20:55:00Z` is absent at `20:59:59.999999999Z` and present at `21:00:00Z`.
>     - The reconstructed (as-traded) OHLC of the fixture bars is unchanged for both epoch styles.
>     - Every daily label is a multiple of `86_400 × 10⁹`, so SPEC-0035 PF-35-6 records brapi as "meets (1)".
>   - *Gate.* `cargo test -p sentinel-providers --locked`, `cargo clippy -p sentinel-providers --all-targets --locked -- -D warnings`, with literal outputs in the handoff.
> - **SPEC-0006 A4.1 — Supervisor, `SHP1` client and control commands.**
>   - **SPEC-0006 A4.1.1 Transport (S3, S1).**
>     - The desktop talks to the host only over `SHP1` (SPEC-0026 §4.3): a Windows Named Pipe `\\.\pipe\sentinel-host-<16 random hex>`, or a Unix Domain Socket `<runtime_dir>/sentinel-host-<16 random hex>.sock`.
>     - `<runtime_dir>` is chosen by this rule, and the first candidate whose full socket path is **at most 100 bytes** wins:
>       1. `$XDG_RUNTIME_DIR/sentinel` (Linux, when the variable is absolute);
>       2. `<data_root>/run`;
>       3. On Linux, `<data_root>/r` with the short socket name `h-<8 hex>.sock`;
>       4. on macOS, the per-user `$TMPDIR` (`std::env::temp_dir()`) plus `sentinel-<16 random hex>/`.

>       **Hardening for every candidate.**
>       - The candidate directory is checked with `symlink_metadata` and refused if it is a symlink.
>       - A directory inside a shared temp folder is always created **fresh**, with a random name, using `create_dir` (which fails if the name exists). An existing one is never reused.
>       - A shared `/tmp` is never used on Linux.
>
>       The supervisor creates the directory with mode `0700`, then verifies the mode and that the current UID owns it (the safe `MetadataExt::uid()` method of SPEC-0026 §4.3.1). It checks the byte length **before** the spawn. If no candidate fits, the state is `faulted` with reason `socket_path_too_long`, and the host is never spawned.
>     - There is never TCP, HTTP or WebSocket, so `check_deps.py` stays unchanged for `sentinel-desktop`.
>     - Framing and DTOs come only from `sentinel_core::shp1`; the desktop never links `sentinel-host` (ADR-0001).
>     - The client authenticates as `ClientRole::Desktop` with the SPEC-0026 §4.3.2 four-message handshake: HMAC-SHA256 with `K_desktop`, a constant-time check of the host MAC, and a 5 s timeout. Every frame payload a JSON control message stays under the per-kind ceilings, and no analytical row ever crosses it (S3, D4).
>   - **SPEC-0006 A4.1.2 Profile and data root (with SPEC-0027 A3).**
>     - `setup` resolves the storage config once with `StorageConfig::for_desktop(..)` (SPEC-0027 A3) and opens `StorageHandles` as today.
>     - It starts the host **only after** `StorageHandles::open` succeeded. The desktop has then run every migration under the exclusive lock (SPEC-0027 A2), so the host never needs to migrate.
>     - It passes exactly `--profile <config.profile()>` and `--data-root <config.data_root>`.
>     - If storage failed to open, the host is not started, and `host_status` reports `disabled` with reason `storage_not_ready`.
>   - **SPEC-0006 A4.1.3 Supervision and recovery (SPEC-0026 §4.6.2; S2, S5).**
>     - *Binary discovery.* The supervisor looks only at `<directory of std::fs::canonicalize(std::env::current_exe()?)>/sentinel-host` (`.exe` on Windows). On macOS, when the canonical executable itself lies under a `*.app/Contents/MacOS` path (a bundled app), the host binary must lie in that same folder, otherwise the state is `disabled` with reason `host_binary_outside_bundle`. An unbundled dev run needs only the canonical sibling. It never searches `PATH`. A missing binary sets state `disabled` with reason `host_binary_missing`, and the app keeps working with local data.
>       - **No override exists in production.** No environment variable, config key, command-line flag or IPC command can change the host program path.
>       - Tests use `Supervisor::with_program(PathBuf)`, which is `pub(crate)` and reachable only from the crate's own `#[cfg(test)]` code and from `tests/` through a `#[cfg(feature = "test-support")]` re-export that release builds never enable.
>       - `setup` always calls `Supervisor::new()` (the `current_exe` sibling). The §6 gate `DESKTOP_HOST_PROGRAM_FIXED_OK` greps `src/lib.rs` and `src/host/**` for `with_program(` outside `#[cfg(test)]` and for any `SENTINEL_HOST` environment variable name.
>     - *Spawn.* `tokio::process::Command` (tokio feature `process`) with:
>       - arguments `serve --mode supervised --ipc-endpoint <E> --auth-token-stdin --data-root <root> --profile <p>`;
>       - `kill_on_drop(true)`, piped `stdin`, null `stdout`, and piped `stderr` forwarded line by line to `tracing` at `debug` on target `sentinel::host`. The host redacts, including its panic hook (SPEC-0026 A2 §0.5.8). The desktop also runs every forwarded line through the same URL/key scrubber (the SPEC-0026 §4.5.1 query-key list) The 8 KiB cap is applied **while reading**: a bounded `read_until(b'\n')` stops at 8 KiB, discards the rest of that line up to the next newline, and only then scrubs. Desktop memory per line is therefore bounded, and a non-`tracing` write can never leak;
>       - on Windows, `CREATE_NO_WINDOW` (`0x0800_0000`) through tokio's own safe `tokio::process::Command::creation_flags`.
>
>       No secret is ever placed in argv or in the environment.
>     - *Token.* 32 bytes from `getrandom` in a `Zeroizing<[u8; 32]>`, written as 64 lowercase hex and `\n` to the child's `stdin` with an async write. `stdin` then stays open as the liveness pipe. `K_desktop` (and, for SPEC-0015/0018 later, `K_squant`) are derived and held in `Zeroizing` buffers. The token is never logged, and its `Debug` prints `"[REDACTED]"`.
>     - *Connect.* Connect is retried every 25 ms for up to 5 s after the spawn, then the handshake runs.
>     - *States (`HostStateDto`).* `starting`, `ready`, `restarting`, `faulted` or `disabled`.
>       - Restart backoff is `250 ms → 500 ms → 1 s → 2 s → 5 s → 10 s` with ±20 % jitter. The breaker moves to `faulted` after 5 crashes within 60 s, and 60 s of health resets the count.
>       - A host exit with code `2` (a configuration or profile refusal) goes straight to `faulted` with reason `host_config_refused`, with no restart loop.
>       - A host exit with code **`3`** (`host_already_running`: an earlier host still holds `host.lock`, for example an orphan finishing its graceful shutdown after a desktop crash) is **retryable**. The state is `restarting` with reason `host_already_running`.
>         - Exit `3` does **not** count toward the crash breaker. It has its own time budget: the supervisor respawns every 1 s until **20 s** have passed since the first exit `3` in a row (the maximum `shutdown_grace_ms` of 15 s plus a 5 s margin).
>         - Only then does the state become `faulted` with reason `host_lock_held`. A lock that never frees therefore never causes an endless loop.
>       - From `faulted`, the new control command `host_restart()` (specta-collected, no arguments) resets the breaker and tries one fresh spawn. The UI offers it as a "Retry" action.
>       - A silence of more than 15 s without a `Heartbeat` counts as a crash.
>       - **Pre-auth denial of service (bounded, not a crash).** On Windows the pipe keeps its default DACL (ADR-0001 §4.1), so another local user can connect, though never authenticate.
>         - The host closes every connection that has not completed the handshake within 5 s (SPEC-0026 §4.3.2), and keeps at most `max_concurrent_connections − 1` unauthenticated connections, closing the oldest when a new one arrives.
>         - This is **bounded, not guaranteed reachable**: under a sustained flood the supervisor's own handshake can be evicted too. The host stays alive, the supervisor keeps retrying (below), and access recovers when the flood stops.
>         - A connect or handshake failure on the supervisor side is **not** a crash. The state becomes `restarting` with reason `host_unreachable`, and the supervisor retries with the restart backoff **without** killing a live host or advancing the crash breaker.
>         - Only a process exit or heartbeat silence counts toward the breaker.
>       - **Kill and wait before every respawn.** The supervisor kills the previous child, if it is still alive, and awaits its exit, bounded by 5 s, before it spawns a new one. If the old child has not exited by then, the state is `faulted` with reason `host_stuck`, and no second host is spawned. The host's own `host.lock` (SPEC-0026 A2 §0.5.2) is the backstop: a second host exits `3` and is retried as above. An orphan from a crashed desktop is not a child of the new desktop, so only the lock and exit `3` cover that case.
>       - Every restart uses a fresh token and endpoint. The vault is then locked again, because nothing caches the passphrase.
>     - *Exit.* On `RunEvent::ExitRequested`, send `host.shutdown`, wait at most 2 s, then close `stdin`. `kill_on_drop` covers the rest. App exit never waits more than 3 s on the host. Every desktop path that calls Tauri's `restart()` (which skips `ExitRequested` and destructors) first runs the same shutdown, bounded at 5 s (SPEC-0006 A4.3, "Restart now").
>     - *S2.* All pipe, socket and process I/O is async on the Tauri runtime. Std mutexes guard only short sections and are never held across `.await`.
>   - **SPEC-0006 A4.1.4 State and commands.**
>     - `AppState` gains one field `pub host: crate::host::HostHandle` (`Clone`; holds the supervisor state and a request channel). `AppState::new` sets `HostHandle::disabled()`, so `tauri::test` and benches are unchanged unless a test attaches a fake host. The SPEC-0006 `vault: RwLock<Option<Vault>>` field stays, but no production code ever sets it (gate `DESKTOP_NO_VAULT_OPEN_OK` below).
>     - New specta-collected control commands. Every DTO is camelCase, with no 64-bit integers (A1):
>
>       | Command | Behaviour |
>       | --- | --- |
>       | `host_status() -> HostStatusDto` | `{ state: HostStateDto, reason: Option<String>, vaultUnlocked: bool, providers: Vec<ProviderStatusDto { providerId, state }>, lastHeartbeatUtc: Option<String> }`, from the last `Heartbeat` and `ProviderHealthChanged` |
>       | `vault_unlock(passphrase: String) -> Result<(), IpcError>` | The string is moved into a `Zeroizing<String>` at once and sent as a binary-secret `vault.unlock` frame (sub-op 1). It is never logged or echoed |
>       | `vault_lock() -> Result<(), IpcError>` | `vault.lock` |
>       | `byok_put_secret(args: ByokPutArgs { providerId, keyName, secret }) -> Result<(), IpcError>` | `providerId` must pass `ProviderId::new` and `keyName` must match `^[a-z0-9_]{1,32}$`; then a binary-secret `vault.put_secret` frame (sub-op 3). `secret` is zeroized as above |
>       | `byok_delete_secret(providerId: String, keyName: String) -> Result<(), IpcError>` | `vault.delete_secret` |
>       | `reset_quota_ledger(providerId: String) -> Result<(), IpcError>` | `quota.reset_provider` (SPEC-0026 A2 §0.5.5, "Supported reset"). The host accepts it only for a fail-closed ledger and refuses it with `QUOTA_RESET_REFUSED` otherwise. Before calling it, the UI shows a confirmation saying that the provider stays unavailable until its current periods end |
>       | `set_provider_opt_in(providerId: String, enabled: bool) -> Result<(), IpcError>` | `provider.set_enabled` (SPEC-0026 A2 §0.5.3) |
>
>     - `list_byok_metadata` now reads the host's `vault.list_metadata`. The DTO, the A1 `json_guard` and the S5 rule are unchanged. A locked vault gives `IpcError::VaultLocked`, and no host gives `IpcError::Host { code: "HOST_UNAVAILABLE" }`. `StorageHealthDto.vaultUnlocked` comes from the last `Heartbeat`.
>     - *S5, user-typed secrets.* A passphrase or an API key typed into the WebView enters the desktop once, inbound only. This is the write-only exception of SPEC-0026 §4.1. Tauri's IPC deserialization buffer is not zeroized; this residual is accepted and documented. No decrypted key ever flows the other way, because the host never sends one.
>     - `IpcError` gains exactly one variant: `Host { code: String }`.
>       - `code` is one of `HOST_UNAVAILABLE`, `HOST_RESTARTED`, `HOST_PROTOCOL`, `TIMEOUT`, or a host code passed through unchanged: `IDENTITY_UNVERIFIED`, `IDENTITY_UNAVAILABLE`, `NO_ROUTE`, `MISSING_CREDENTIAL`, `OPT_IN_REQUIRED`, `BUSY`, `UPSTREAM`, `RATE_LIMITED`, `PRODUCER_STAMP`, `PRODUCER_DUPLICATE`, `PRODUCER_BASIS`, `PRODUCER_PARSE`, `PROVIDER_PLAN_UNSUPPORTED`, `INVALID_CREDENTIAL` *(Amendment A8: through `IpcError::CredentialRejected`, not `Host`)*, `IDENTITY_MISMATCH`, `STORAGE`, `CANCELLED`, `HOST_SHUTTING_DOWN`, `HOST_RESTARTED`, `QUOTA_EXHAUSTED`, `QUOTA_RESET_REFUSED`, `FORCE_TOO_SOON`, `FORBIDDEN_ROLE`, `NOT_AVAILABLE`.
>       - The host's `VAULT_LOCKED` maps to the existing `IpcError::VaultLocked`, and `INVALID_ARGUMENT` maps to `IpcError::InvalidArgument`. Any other code becomes `HOST_PROTOCOL`, except `INVALID_CREDENTIAL`, which maps to `IpcError::CredentialRejected` (Amendment A8).
>       - `ipc_error.rs` is a serialization point with SPEC-0015's one variant (the second branch to merge rebases).
>   - **SPEC-0006 A4.1.5 Dependencies (closes the A1 list again).**
>     - `tokio` gains the features `net`, `process` and `io-util`.
>     - New: `hmac = "0.13"`, `sha2 = "0.11.3"`, `subtle = "2.6"`, `getrandom = "0.4"`, `zeroize = "1.9"`, `hex = "0.4"`. All are already in `Cargo.lock`; the lockfile diff adds edges from `sentinel-desktop` and one package, `signal-hook-registry` (Unix-only, pulled by tokio `process`; corrected by PR #118).
>     - None is an HTTP, WebSocket or DB crate, so the `sentinel-desktop` row of `tools/check_deps.py` is unchanged and still passes.
> - **SPEC-0006 A4.2 — The chart path: on-demand sync and how the result flows back.**
>   - **SPEC-0006 A4.2.1 Command.**
>
>     ```text
>     request_ohlcv_sync(args: OhlcvSyncArgs) -> Result<OhlcvSyncDto, IpcError>
>     OhlcvSyncArgs { figi, ticker, exchange: Option<String>, startDate: Option<String /*YYYY-MM-DD*/>, endDate: Option<String>, force: bool }
>     OhlcvSyncDto  { state: "completed" | "fresh" | "running", jobId: String, providerId: Option<String>,
>                     rowsWritten: u32, completedAtUtc: Option<String>, freshness: FreshnessCodeDto }
>     ```
>
>     - The control command is specta-collected; its payload is a few hundred bytes of JSON (S3).
>     - Arguments are validated as SPEC-0026 A2 §0.5.5 does.
>     - `ticker` is the symbol the user typed, as normalized by the shell. `exchange` is the exchange token the user typed (`ResolvedIdentityDto.exchange` echoes it on `main`, `commands/identity.rs:133-162`). It is a SPEC-0025 §4.1.4 token: a MIC (`BVMF`, `XNYS`, `XNAS`, `ARCX`), an alias (`B3`) or a composite (`BZ`, `US`).
>       - When the resolved identity has no exchange (the user typed none), the command fails with `IpcError::InvalidArgument { field: "exchange" }` before any host call, and the widget asks for a qualified symbol such as `PETR4 B3`.
>       - The host maps the token to its route and re-verifies `(ticker, exchange)` against the FIGI (D1) before any vendor call (SPEC-0026 A2 §0.5.4–§0.5.5).
>     - The bridge holds at most one in-flight request per FIGI: concurrent calls for one FIGI share one `provider.trigger_sync` frame and one result.
>     - `Fresh` returns at once with `state: "fresh"`.
>     - `Accepted` or `Joined` waits for that job's terminal `HostEvent` (a per-job `tokio::sync::watch` in the bridge) for at most 60 s:
>       - `DataReady` gives `completed`, with `rowsWritten` saturated to `u32`;
>       - `JobFailed` gives `Err(IpcError::Host { code })`;
>       - a host restart while waiting gives `Err(Host { code: "HOST_RESTARTED" })`;
>       - the timeout gives `state: "running"`, and the panel may call again (it joins the same job).
>     - `freshness` is always `"*"` (`DelayedEod`) for daily bars (D5).
>   - **SPEC-0006 A4.2.2 How results flow back (D2, S4, S3/D4).**
>     1. **Bars never ride `SHP1` or the DataHub.** The host persists them, and the widget reads them only through `fetch_ohlcv_arrow` (§4.4), the single sanctioned path for history (Arrow IPC, S3/D4; often over 1,000 rows).
>     2. **The DataHub carries live envelopes only** (D2). The host publishes none in SPEC-0026 M1, so SPEC-0006 A4.1/SPEC-0006 A4.2 forward no topic demand and publish nothing into the broker. The broker stays the only injection point; SPEC-0006 A4.5 adds the live bridge through `BrokerPublisher`.
>     3. **Completion is a typed control response to the panel that asked** (S3). The panel then re-reads storage. It keeps no parallel cache: its drawn series is display state rebuilt from each `fetch_ohlcv_arrow` result (S4).
>     4. **A panel never contacts a vendor** (S4). It asks the composition host, which owns ingestion, and reads the one local store.
>     5. **Limit.** A panel that did not ask is not told when another panel's sync completes. Every M1 sync is started by the panel that waits for it, so this is enough for M1. A DataHub-level "dataset updated" notification is owner decision X-26-PA2-3 (SPEC-0026 A2 §0.10).
>   - **SPEC-0006 A4.2.3 The desktop DuckDB view sees host-written Parquet with no refresh or re-attach.** This follows from SPEC-0003 A3 rule W3:
>     - every `AnalyticalStore` query lists its files on disk when it runs (`partitions::paths`) and passes that list to `read_parquet`;
>     - there is no catalog, view or `ATTACH`;
>     - the host commits each file atomically (`persist_noclobber`), and its temp files never match `*.parquet`.
>
>     The next `fetch_ohlcv_arrow` after `DataReady` therefore returns the new bars from the `AnalyticalStore` the desktop already holds. The desktop keeps its read-write `analytical.duckdb` connection (only it opens that file, W2). Moving to the SA-1 `AnalyticalReader` is optional and would need its own A4 follow-up.
>   - **SPEC-0006 A4.2.4 Identity port (SPEC-0025 CS-5 desktop side, §4.6 item 8).**
>     - An `IdentityResolutionPort` over the `SHP1` `identity.resolve` op, with a 2.5 s timeout (SPEC-0025 §4.5.2). No host, or a timeout, gives `IdentityResolution::Unavailable`.
>     - It is created once, with an internal handle that follows host restarts, and attached with `commands::identity::attach_identity_port(&app_state, port)` **exactly once**, after the first successful handshake.
>     - The synchronous `EntityResolver` slot stays bound to the local index (SPEC-0025 §4.5.1).
>   - **SPEC-0006 A4.2.5 Single-writer gates** (SPEC-0003 A3 W1, W5; §6 additions):
>
>     ```bash
>     python3 -c "import pathlib,re; bad=[str(p) for p in pathlib.Path('apps/desktop/src-tauri/src').rglob('*.rs') if re.search(r'\b(ParquetWriter|write_raw_ohlcv\w*|write_corporate_actions\w*|write_macro_vintages\w*|write_extracted_kpis\w*|write_immutable_snapshot)\b', p.read_text(encoding='utf-8'))]; assert not bad, bad; print('DESKTOP_NO_ANALYTICAL_WRITER_OK')"
>     python3 -c "import pathlib,re; bad=[str(p) for p in pathlib.Path('apps/desktop/src-tauri/src').rglob('*.rs') if re.search(r'\bVault::open\w*|\bput_provider_entitlement\b|\bput_ingestion_job\b', p.read_text(encoding='utf-8'))]; assert not bad, bad; print('DESKTOP_NO_VAULT_OPEN_OK')"
>     ```
> - **SPEC-0006 A4.3 — XS-27-1b and the KEYS/SOURCES surface.**
>   - SPEC-0027 A3 moves XS-27-1 item 1 (the profile wiring) into SPEC-0027 itself as XS-27-1a. The rest of XS-27-1 lands here, because the vault now lives in the host:
>     - **Keyring unlock (SPEC-0027 Q3 default).** Read the 32-byte material from the exact `StorageProfile::vault_keyring_entry(profile)` pair, never by wildcard, and send it as a binary-secret `vault.unlock` sub-op 2 frame. It needs an OS keyring crate, which is a new dependency and owner decision A4-Q2. Until that is decided, only passphrase unlock (SPEC-0006 A4.1) exists.
>     - **Refusal mapping.** Every non-destructive refusal of SPEC-0027 §4.9 maps to a stable `IpcError::Storage { code }` or `Host { code }`, with no reset offer.
>     - **Scheduling.** Once per local day after storage is ready, the desktop calls `StateStore::backup_now(today)` and `collect_garbage(&config, now, false)`. The GC only removes temp files older than 6 h, so it never races a host write.
>     - **Restore is a restart-required flow (SPEC-0027 A2.4).** `AppState.storage` stays the SPEC-0006 `OnceCell<StorageHandles>`, and the handles are `Clone`, so a running desktop cannot reliably drop every clone. The desktop therefore never restores while storage is open. Instead:
>       1. **Request.** The control command `request_state_restore(set: BackupSetDto)` validates the set name (the SPEC-0027 §4.10 patterns). It writes `<data_root>/pending-restore.json` with `{ version: 1, set, created_at, nonce }`, where the nonce is 16 random lowercase hex characters (temp file, `sync_all`, rename, then a sync of `<data_root>` on Unix). It answers "restart required". `cancel_state_restore()` deletes the marker. The UI shows the pending restore with **Restart now** and **Cancel** actions.
>          - **The nonce is the restore id** *(issue #90)*. `setup` passes it to `restore_state_backup` (SPEC-0027 §4.10), which names the aside folder `backups/pre-restore-<nonce>/` and the temp copy `.restore-state.sqlite3-<nonce>.tmp` after it. A crashed restore can therefore always be matched to its marker.
>       2. **Restart now.** Before calling Tauri's `restart()`, the desktop sends `host.shutdown` and awaits the child's exit for at most 5 s, then kills it and waits. This matters because `restart()` exits the process without running destructors (`kill_on_drop` never fires), and an orphan host would keep its shared state lock through its graceful shutdown.
>       3. **At the next start**, `setup` runs these steps **before** `StorageHandles::open` and before any host spawn:
>          - **One handler** *(issue #90)*. Before it reads any marker, `setup` takes an exclusive, no-wait `File::try_lock` on `<data_root>/pending-restore.lock` and holds it until this step ends.
>            - If another instance holds it, this instance skips every step below except "Reconcile first". It never reads, renames or deletes a marker, so a second instance started during the 17 s wait can never delete the first instance's live `.inflight` marker or lose its request.
>            - The OS releases the lock when a process dies, so a crashed instance never blocks the next start.
>            - A single-instance guard for the desktop as a whole is not part of this Spec.
>          - **Reconcile first, at every start** *(issue #90)*. `setup` calls `reconcile_restore(&config)` (SPEC-0027 §4.10) whether or not a marker exists, inside the "Wait for the lock" loop below. A restore that a crash or a power loss interrupted can leave a half-moved store: a main file without its `-wal`, or no main file, which an open would create as a fresh empty `state.sqlite3`. Reconciliation brings it back to one whole state before anything opens it.
>            - `Ok(None)`: nothing was unfinished.
>            - `Ok(Some(report))`: the interrupted restore was **rolled back** (the swap had not happened, so the state is as it was before) or **completed** (the swap had happened). The outcome, restore id and set are logged (redacted) and shown in the UI.
>            - **Any error** (a state that cannot be classified, an I/O error, or still `StoreBusy` after 17 s): `setup` does **not** open storage and does **not** spawn the host. Every marker is kept. Storage stays `NotReady`, and the UI shows the recovery message: the report's list of every file and where it is now, and "restart Sentinel to retry, or move the files back by hand". Storage itself also refuses to open over an unfinished restore (SPEC-0027 §4.3), so no process can silently open a wrong store.
>          - **Read and re-validate.** An unparsable marker, an unknown `version`, a set name that fails the §4.10 patterns, or a nonce that is not 16 lowercase hex characters is logged (redacted), deleted, and reported in the UI. The app then continues **without** restoring: a bad marker never stops the app from starting.
>          - **Expiry.** A marker older than **10 minutes** (`created_at`) is not applied. A deferred request therefore never silently replaces state the user changed in the meantime (new keys, watchlists, layouts). *(Clarified by issue #90.)*
>            - The marker is kept unchanged, and the UI asks at each start until the user answers: "restore the backup of <set> requested at <time>?", with **Restore** or **Discard**.
>            - **Discard** deletes the marker.
>            - **Restore** rewrites the marker with the same set, a fresh `created_at` and a new nonce (same write rule as step 1), and answers "restart required". The restore then runs at the next start under the normal rules. A running app never restores its open store.
>          - **Crash safety.** The marker is renamed to `pending-restore.inflight` (then `<data_root>` is synced on Unix) before the restore starts. If an `.inflight` marker is found at start, the earlier restore was interrupted. "Reconcile first" has already restored a whole state by then. The marker is reported with that outcome: *completed* or *rolled back*. For `Ok(None)`, the outcome is *completed* if `backups/pre-restore-<nonce>/restore.plan` reads `state=completed`, and otherwise "the restore did not complete; the state is unchanged". It is deleted only after `reconcile_restore` returned `Ok`. It is **not** retried automatically, so a crash inside the restore can never loop, and a crash after a successful swap is reported as completed, not as a failure.
>          - **Wait for the lock.** The desktop waits, with a bounded splash, until `<data_root>/host/host.lock` is free (an orphan host still shutting down) and `reconcile_restore` and `restore_state_backup` stop returning `StoreBusy`. It retries every 100 ms for at most **17 s**, which covers the maximum `shutdown_grace_ms` of 15 s plus a 2 s margin.
>          - **Outcome.**
>            - On success the `.inflight` marker is deleted.
>            - On a refusal in SPEC-0027 restore steps 1–5, nothing has moved. The marker is deleted and the `RestoreReport` is shown, with no reset offer.
>            - A `RestoreFailed` from SPEC-0027 restore steps 6–8 has already been reconciled by the restore itself (its step 9). If that rolled it back, the marker is deleted and the report is shown. If its plan is still `set_aside` (the reconcile refused), the "Any error" rule above applies, and the `.inflight` marker is kept.
>            - If it is still `StoreBusy` after 17 s, the marker is put back as `pending-restore.json`, the UI shows "restore still pending: storage is busy", and the app continues on the unchanged state. The request is kept, not lost.
>          - Only after this does `setup` open storage and spawn the host.

>       Migrations need no flow: the desktop opens and migrates storage before it ever spawns the host (SPEC-0006 A4.1.2). No path ever needs to stop a running host for storage.
>       - *Tests:*
>         - `pending_restore_runs_before_storage_opens`: with a fresh marker, `setup` restores before any `StateStore::open`, deletes the marker, then opens.
>         - `pending_restore_waits_for_an_orphan_host`: a fake host holds the shared lock and `host.lock` for 3 s. The restore then succeeds within the 17 s bound, and the marker is gone.
>         - `pending_restore_still_busy_keeps_the_marker`: the lock is held for 30 s. After 17 s, the marker is back as `pending-restore.json` and storage opens on the unchanged state.
>         - `bad_or_expired_or_inflight_marker_never_blocks_start`: each case starts the app normally. A bad marker is deleted. An expired marker is kept and asks at each start: **Discard** deletes it, and **Restore** rewrites it with a fresh `created_at` and a new nonce and restores nothing in that run. An `.inflight` marker with nothing unfinished and no completed plan is reported as "did not complete; the state is unchanged" and deleted.
>         - `interrupted_restore_is_reconciled_before_storage_opens` *(issue #90)*: the test builds each crash state of SPEC-0027 §4.10 on disk in the plan format, with a `.inflight` marker whose nonce names the aside folder. The states are: a `-wal` set aside with the main file in place, the main file set aside with no main file in place, and the swap done with the plan still `set_aside`. In each case `setup` reconciles before any `StateStore::open`. The first two roll back, and the store opens with the original rows, including the `-wal`-only rows. The third completes, and the store opens with the backup's rows. Each run reports the outcome and deletes the marker after the reconcile, and never yields an empty store.
>         - `unreconcilable_restore_keeps_storage_closed` *(issue #90)*: a listed file that is present both in the aside folder and at its original path leaves storage `NotReady` with the recovery message. No host is spawned, the `.inflight` marker and every file stay where they were, and a restart gives the same result.
>         - `second_instance_never_touches_the_markers` *(issue #90)*: while the test holds `pending-restore.lock`, `setup` leaves `pending-restore.json` and `pending-restore.inflight` byte-identical.
>         - `request_state_restore` refuses a bad set name, with no marker written, and `cancel_state_restore` removes the marker.
>     - **Audit.** `audit()` results are exposed through a control command for the quarantine view.
>   - TS wrappers for every A4 command live in `apps/desktop/src/ipc/host.ts`, inside §2. The panels that use them (vault unlock, key entry, COTAHIST opt-in, host status) are **outside** this Spec's boundary: cross-spec need **X-06-A4-1**, for SPEC-0020 (shell and launchpad UI) or a small KEYS Spec, an owner decision. The chart gate of SPEC-0026 A2 §0.9 needs them.
>   - **X-06-A4-3, for SPEC-0008 (`G` widget).** The chart triggers the sync: on mount and on a symbol change it calls `request_ohlcv_sync(figi, ticker, exchange)`, then re-runs `fetch_ohlcv_arrow` on `completed` or `fresh`. On `running` it shows the stored bars and calls again. On an `IpcError::Host` code it shows a typed empty state. The chart gate of SPEC-0026 A2 §0.9 needs it.
> - **SPEC-0006 A4.4 — Sidecar bundling (release only).**
>   - `tauri.conf.json` is **not** changed: `tauri-build` resolves `externalBin` on every build, so a missing sidecar would break `cargo build` and `cargo test -p sentinel-desktop` and CI.
>   - A release-only overlay `apps/desktop/src-tauri/tauri.bundle.conf.json` (inside §2) holds `{ "bundle": { "externalBin": ["binaries/sentinel-host"] } }` and is passed with `--config` at bundle time only.
>   - The bundler then places the binary next to the main executable, so the SPEC-0006 A4.1.3 discovery rule holds unchanged.
>   - Copying the release `sentinel-host` to `apps/desktop/src-tauri/binaries/sentinel-host-<target-triple>` before `tauri build --config tauri.bundle.conf.json` is a release-packaging step outside §2: cross-spec need **X-06-A4-2** (SPEC-0001 follow-up), owned together with the overlay's use. `binaries/` is git-ignored.
>   - *Check:* `cargo test -p sentinel-desktop --locked` passes on a clean checkout with no `binaries/` folder.
>   - Dev runs need no bundling: `cargo build -p sentinel-host` puts the binary in the same target folder as the desktop executable.
> - **SPEC-0006 A4.5 — Live bridge (with SPEC-0026 M2).** SPEC-0026 §4.8 item 4 as written:
>   - `HostDataHubBridge` decodes `DataHubEnvelope` frames and calls `broker.publisher().publish(envelope).await`;
>   - it forwards `0 → 1` / `1 → 0` demand and replays subscriptions after a restart;
>   - it moves host-fed topics to `S` after 15 s of host silence.
>
>   **SPEC-0006 A4.5 also supplies the real `BaseRequestSink`.** SPEC-0006 A6.1 (the desktop half of the SPEC-0026 A1.1 (text PR #74 and code PR #75, both merged; owner approval 2026-12-08/09, recorded in `docs/ledger.json`) pre-wire slice) adds a desktop task, `datahub/base_request_pump.rs`. Spawned in `setup`, `run_base_request_pump(broker, Arc<dyn BaseRequestSink>)` drains `take_base_requests()` (A6) into a `BaseRequestSink`, which is the `NoopBaseRequestSink` until the bridge exists. SPEC-0006 A4.5 passes its own sink to that same task, and the trait, task and loop stay unchanged. The sink sends one `datahub.request_snapshot` frame per reported topic over the authenticated `SHP1` connection, using A1.1's `DataHubRequestSnapshotDto`.
>   - It applies **no** `SnapshotRequestGate`: the broker's `BASE_REQUEST_MIN_INTERVAL` (1 s, A6) already limits what the pump reports, and the gate belongs to the host side (SPEC-0026 A2 M2).
>   - Until SPEC-0026 M2 serves the op, SPEC-0026 M1 answers `NOT_AVAILABLE`, so SPEC-0006 A4.1 and SPEC-0006 A4.2 keep the no-op sink.
>   - SPEC-0006 A4.5 is specified here only by reference and is implemented after SPEC-0026 M2.
> - **Tests (binding, `apps/desktop/src-tauri/tests/host_bridge.rs`).** A fake host is built in the test from `sentinel_core::shp1`; the test never links `sentinel-host`.
>   - `handshake_as_desktop_succeeds_and_a_wrong_host_mac_is_refused`.
>   - `request_ohlcv_sync_maps_every_terminal_event`: `DataReady` → `completed`; `JobFailed(UPSTREAM)` → `Err(Host { code: "UPSTREAM" })`; `Fresh` → `fresh` with no wait; timeout → `running` (paused clock); a restart while waiting → `HOST_RESTARTED`.
>   - `concurrent_syncs_for_one_figi_send_one_frame`: three calls give one `provider.trigger_sync` frame and three identical results.
>   - `host_written_partition_is_visible_without_reopen`: the test writes through `ParquetWriter` into the data root of an `AppState` whose `AnalyticalStore` is already open, and the next `fetch_ohlcv_arrow` returns the new rows.
>   - `supervisor_spawn_contract`: the test binary re-executes itself as a fake host and asserts:
>     - argv holds `--profile`, `--data-root`, `--ipc-endpoint` and `--auth-token-stdin`, and no secret;
>     - the token arrives on stdin as 64 hex characters;
>     - a closed stdin makes the fake exit;
>     - exit code `2` gives `faulted` with no restart;
>     - a fake host that exits `3` for 6 s (lock held) and then starts gives `restarting` and then `ready`, and the crash breaker count stays 0. A fake host that exits `3` for 25 s gives `faulted` with reason `host_lock_held` after 20 s (paused clock), and `host_restart()` then spawns once more;
>     - five crashes within 60 s give `faulted` (paused clock);
>     - a missing binary gives `disabled`;
>     - a long `data_root` still yields a socket path of at most 100 bytes through the shortened fallbacks, or `faulted` with `socket_path_too_long`, and never a spawn with an over-long endpoint;
>     - a pre-created directory or symlink at a fallback candidate is never reused;
>     - launching the desktop through a symlink still finds the sibling of the canonical executable;
>     - 50 connect or handshake failures (a fake host that never answers the handshake) leave the state `restarting` / `host_unreachable`, never `faulted`, and the live fake host is not killed;
>     - a forwarded stderr line containing `?token=CANARY-API-KEY-88` reaches `tracing` scrubbed, and a 20 KiB line is cut to 8 KiB.
>   - `identity_port_is_attached_exactly_once` (SPEC-0006 A4.2.4; with the SPEC-0025 desktop hunks).
>   - The S5 extension of `tests/s5_tracing.rs`: the canaries `CANARY-VAULT-PASS-99` (passphrase), `CANARY-API-KEY-88` (key) and the session token never appear in captured `tracing` output, in any `IpcError` or in `bindings.ts`.
>   - `bindings_sync` passes with the regenerated `bindings.ts`. The every-handler-collected-or-binary test passes.
>   - `DESKTOP_NO_ANALYTICAL_WRITER_OK`, `DESKTOP_NO_VAULT_OPEN_OK` and `python3 tools/check_deps.py` pass.
> - **Budgets.**
>   - `request_ohlcv_sync` overhead against the fake host, excluding the host job: **< 2 ms p95**.
>   - Supervisor spawn to `ready` against the real M1 host, release build: recorded, gate **< 500 ms**.
>   - Desktop RSS increase with the bridge idle: **≤ 8 MB**.
>   - The §5 gates are unchanged.
> - **Open questions for the owner.**
>   - **A4-Q1 — Where the KEYS/SOURCES UI lives (X-06-A4-1).** **Decided (Tech Lead, 2026-12-09; the owner may overrule): a SPEC-0020 follow-up milestone.** The `G` sync trigger (X-06-A4-3) goes to a SPEC-0008 amendment.
>     - *KEYS provider labels (owner ruling, 2026-12-09):* each BYOK key row names its market and the vendor whose key it takes (`Brazil equities (brapi)`, `US equities (Tiingo)`), because the no-brand-name rule (`apps/desktop/AGENTS.md` §2) is about third-party terminal trade dress, not key settings; this exemption covers the KEYS provider list only.
>   - **A4-Q2 — OS keyring crate for the default unlock.** **Decided (owner, 2026-12-09): deferred.** Passphrase unlock ships first (SPEC-0006 A4.1). The keyring comes later, with its `deny.toml` review, in SPEC-0006 A4.3.
>
> **Amendment A5 (2026-12-08, Architect — issue #27 items 6, 7 and 8; owner decisions of the issue #27/#29/#30 triage; audited against `main` @ `0db16d7`):** §4.2.1 rule 2, §4.2.1 "Read-only subscriptions", the §4.3 `subscribe_topic` line and the §4.3 `IpcError::Storage` row are corrected in place; this block lists every change and why. The code side (the `MAX_TOPICS` doc comment and the page-load hook) ships in the issue #27 follow-up code PR, inside the §2 boundary; that PR also carries fixes that need no spec text (sink-panic containment, item c3, and the `dropped` reset on last-sink teardown, item c6).
> - **Numbering.** A3 is taken by F-D3 (2026-12-08). SPEC-0026 §2 and §4.8 item 4 reserve A4 for the desktop host-bridge follow-up, so this block is A5. SPEC-0025 (lines 24, 90, 92, 992, 1030) and SPEC-0026 (lines 69, 93, 460, 619, 632-633 at the `0db16d7` audit; 72, 96, 468, 627, 640-641 after SPEC-0026 Amendment A1; including §4.8 item 4) still name "SPEC-0006 A3" for SPEC-0025 CS-4; that reservation collides with F-D3, and CS-4 takes the next free number when it lands (the Architect renames those references then; tracked as `docs/ledger.json` open risk R9). Proposed Amendment PA-1 took the next free number, A6, at its owner sign-off on 2026-12-08; CS-4 had not taken a number by then (Amendment A6 below).
> - **A5.1 — Topic eviction resets the sequence high-water mark (§4.2.1 rule 2 vs §4.2.2 Bounds; issue #27 item 6).**
>   - *Finding.* The topic table is bounded at `MAX_TOPICS = 4096` (`datahub/broker.rs:42`). When it is full, `Hub::topic_mut` (`broker.rs:358-379`) removes the whole `TopicState` of the topic without subscribers whose last receipt is oldest. That state holds the per-provider high-water marks (`seq_by_provider`, `broker.rs:269`). `accept()` creates topic state even for topics without subscribers (`broker.rs:587`). When an evicted topic comes back, `TopicState::new` starts with an empty map (`broker.rs:292`), so the first sequence of each provider is accepted whatever its value (`broker.rs:600-603`). Rule 2 therefore does not hold across an eviction. This is theoretical at today's topic counts.
>   - *Decision (owner: option A, documented limit).* §4.2.1 rule 2 gains a *Limit* paragraph: eviction drops the high-water marks with the topic state, a topic with a subscriber is never evicted, and `accept` fails with `CoreError::Provider` when nothing can be evicted. The code PR repeats this on the `MAX_TOPICS` doc comment.
>   - *Not chosen now:* a bounded tombstone map of evicted high-water marks, a fail-loud "topic table full" that never evicts sequence state, and no topic state for topics without subscribers (a late subscriber would lose freshness and sequence state). Revisit when SPEC-0007 or gap-G1 producers bring real topic counts.
> - **A5.2 — A WebView reload does not make `Channel::send` fail (§4.2.1 "Read-only subscriptions"; issue #27 item 7).**
>   - *Finding.* `ChannelSink::send_frame` is `Channel::send(..).is_ok()` (`commands/datahub.rs:24-30`). In Tauri 2.13.0 (`Cargo.lock`), `JavaScriptChannelId::channel_on` (`tauri-2.13.0/src/ipc/channel.rs:273-333`) sends raw bodies under 1,024 bytes with `webview.eval`, which still succeeds after a reload because the label stays registered. For larger bodies, `ChannelDataIpcQueue::insert_if(.., || webview.is_registered())` returns `None` once the webview is gone, and the closure returns `Ok(())` anyway. The dead-sink path (`broker.rs:998-1001`, `drop_dead` at `:837-842`) therefore never runs on a reload. The TS client unsubscribes only when its disposer runs (`src/ipc/datahub_client.ts:63-70`), and the only `pagehide` handler flushes tabs (`src/shell/Shell.ts:198`). Every reload would leave orphan subscriptions, with their rings and replay caches, until app exit. Live subscriptions already exist today (`src/shell/PanelView.ts:937` subscribes for freshness).
>   - *Decision (owner: fix now).* §4.2.1 "Read-only subscriptions" no longer claims that a reload makes `Channel::send` fail. Every subscription records the label of the WebView that made it, and a `PageLoadEvent::Started` on that WebView (the builder's `on_page_load` hook in `build_app`) removes all of its subscriptions, with the same teardown and the same `channel_failures` counter.
>   - *Contract impact.* `subscribe_topic` becomes generic over `R: tauri::Runtime` and takes the injected `tauri::Webview<R>`, as §4.3 already requires for commands that take a `Channel`. The JS payload, `bindings.ts` and `BINARY_COMMANDS` are unchanged. The broker gains a non-trait owner-tagged subscribe and an `unsubscribe_owner(label)` accessor.
>   - *Residual (accepted).* A subscribe still in flight from the old page can land after `Started`. It is still tagged with that WebView's label, so it stays orphaned until that WebView's next page load (or app exit). This is rare and bounded by one subscription per in-flight call.
> - **A5.3 — Storage warnings may contain local paths (§4.3 `IpcError::Storage` row; issue #27 item 8).**
>   - *Finding.* `IpcError::from_storage` logs the full `StorageError` at `warn` on target `sentinel::ipc` (`ipc_error.rs:62-66`). DuckDB messages may contain filesystem paths, and so may the user name inside them. The WebView only ever gets the stable variant name, as §4.3 requires, and Rule S5 covers credentials, not paths. The desktop installs no `tracing` subscriber today (`main.rs` only calls `run()`, and `src-tauri/Cargo.toml` has `tracing` but no subscriber crate or log plugin), so the event currently goes nowhere.
>   - *Decision (owner: accepted risk, also recorded in `docs/ledger.json` decisions).* The §4.3 `IpcError::Storage` row now accepts local paths in these `tracing` warnings and hands path and user-name redaction to whichever Spec first installs a `tracing` subscriber or file sink in the desktop. No code change.
>
> **Amendment A6 (2026-12-08, Architect — "base wanted" signal; issue #32 option 1(a); also covers issue #27 item c8 and settles issue #27 item c1; owner sign-off of Proposed Amendment PA-1 on 2026-12-08; audited against `main` @ `0db16d7`; body text synced with the broker code on `feat/spec-0006-a6-base-wanted` @ `3699536`):** §4.2.2 gains the "Base wanted" bullet and a *Limit* paragraph under "Bounds", and §7 gains the base-wanted criterion, all in place; this block lists every change and why. It owns the problem statement, the evidence, the decision and the rejected options. SPEC-0007 Amendment A5 (the snapshot-now handle) and SPEC-0026 Amendment A1 (the `datahub.request_snapshot` transport) record only their own contract parts. Line references are those of the `0db16d7` audit; later merges have moved some of them.
> - **Numbering.** `PA-1` was a provisional proposed-amendment label shared by SPEC-0006, SPEC-0007 and SPEC-0026; it was never a PersonalBB audit item ID (`P-NN`). At sign-off each Spec gave it its next free amendment number: A6 here, A5 in SPEC-0007 and A1 in SPEC-0026. In this Spec, A3 is F-D3, A4 stays reserved for the desktop host-bridge follow-up (SPEC-0026 §2 and §4.8 item 4) and A5 is the issue #27 amendment above. SPEC-0025 CS-4 still names "SPEC-0006 A3", which F-D3 took, and had not taken a new number at this sign-off, so CS-4 takes the next free number after A6 (see A5 "Numbering"; `docs/ledger.json` open risk R9). The bridge half of A6 belongs in the A4 host-bridge follow-up.
> - **Owner sign-off (2026-12-08).** The owner approved option 1(a) as proposed and asked for it to be implemented. The three open questions take their proposed defaults (see "Open questions, resolved at sign-off" below): OQ-1 no broker heartbeat, with the limit documented; OQ-2 an accepted `Status` does not raise the flag; OQ-3 a minimum interval of 1 s per topic. The §5 accounting finding at the end of this block is **not** part of this sign-off and stays an open owner decision.
> - **Problem.** A book subscriber can wait for a base `BookSnapshot` for up to one producer snapshot period, and nothing tells the producer that a base is wanted.
>   - *Newcomer.* A book sink that subscribes while the topic's replay cache is empty gets one `S` + `resyncRequired` freshness frame and is marked `awaiting_base` (`broker.rs:733-741`, `:768-772`). The cache is empty if it was never filled, or after an append would have exceeded `ring.max_bytes()` and wiped it (`broker.rs:226-248`; 4,096 × 160 B = 655,360 B for a book topic, `ring_buffer.rs:33`, `TopicPolicy::for_topic`). The ring is left alone, so `accept()` keeps returning `Ok` for deltas and the producer is never told (`tests/datahub_broker.rs:564` `replay_overflow_only_resyncs_the_new_sink`, lines 605-616). The newcomer waits for the producer's next periodic snapshot: 60 s for SPEC-0007 supervisors (`PERIODIC_SNAPSHOT_EVERY`, `ws_supervisor.rs:61`), which every venue `supervisor()` builder hard-codes through `SupervisorConfig::default()`.
>   - *Broker-forced resync (issue #27 item c8).* `restore_book_resync` (`broker.rs:1057-1083`) and poison recovery (`broker.rs:875-888`) put the ring into awaiting-snapshot without telling the producer. It learns only when its next delta is rejected with `CoreError::Provider("… resync required, send a book snapshot")` (`broker.rs:630-643`).
>   - *Across processes.* `publish -> Result` (`sentinel_core::DataHubPublisher`) cannot carry that answer across SPEC-0026. `HostIngestPublisher::publish` validates and enqueues inside the host (SPEC-0026 §4.4.1 items 1 and 3), so a desktop broker error never reaches the connector. The host also drops a book topic's queued deltas on queue overflow and synthesizes `Status(Resyncing)` (SPEC-0026 §4.4.1 item 3) without telling the connector.
>   - *Demand does not show newcomers.* The desktop `HostDataHubBridge` forwards only `0 → 1` / `1 → 0` topic demand (SPEC-0026 §4.1 diagram, §4.8 item 4). A second panel that joins an already-live topic emits no `datahub.subscribe`.
>   - *Reach today.* None in production: no vendor producer runs in the desktop (A1, gap G1). The book consumers are SPEC-0021 and SPEC-0036; SPEC-0020 M2 renders no market data.
> - **Decision (option 1(a); §4.2.2 "Base wanted" bullet, in place).**
>   - *Broker (this Spec).* Each book topic gets a "base wanted" flag. It is raised when a book sink joins without a usable replay (`awaiting_base`) and on every resync the broker forces itself: ring overflow, `restore_book_resync` and poison recovery. It clears when an accepted `BookSnapshot` is flushed. The broker exposes it through **non-trait** `DataHubBroker` methods: `take_base_requests(&self) -> Vec<DataHubTopic>` (the name PA-1 suggested, kept by the code), deduplicated per topic, and `base_requests_notified(&self) -> tokio::sync::futures::Notified<'_>` over a broker-held `tokio::sync::Notify`, so a consumer waits without polling. A topic is reported at most once per per-topic minimum interval of 1 s (OQ-3, the SPEC-0007 floor), measured from its last report.
>     - *Inside the window.* A flag raised while the topic's window is still open is never dropped. It stays pending, and `take_base_requests()` leaves it out until the window ends. If an accepted `BookSnapshot` is flushed first, the flag clears and nothing is reported.
>     - *Wake-up at window end.* The broker's flush tick (§4.2.2, every 8 or 16 ms) checks pending topics. When a pending topic's window has elapsed, it calls `notify_one()` on the `Notify` (which stores a permit if no consumer is waiting yet). A consumer that drained an empty list for a topic inside its window is therefore woken once the window ends, without polling and without a second subscribe. `publish -> Result`, `DataHubPublisher`, `DataHubSubscriber` and `DataHubSink` are unchanged. Setting the flag happens under the existing hub lock and never blocks (S2, D2).
>   - *Teardown.* PA-1 left this implicit; the body now states it. When a topic loses its last WebView frame subscriber (`unsubscribe_topic`, a failed `Channel::send`, or the A5 page-load teardown through `unsubscribe_owner`), its flag is cleared and never reported, because nobody waits for that base. The topic keeps its last-report instant while its state exists, so a quick re-subscribe still honours the window. An evicted topic (§4.2.1, A5) has no subscriber and loses both with its state.
>   - *Transport (SPEC-0026 A1).* A **new** `SHP1` control op, `datahub.request_snapshot`, carries the request from the desktop to the host, because demand forwarding cannot see newcomers. The host raises the same request internally when its own book queue overflows.
>   - *Producer response (SPEC-0007 A5).* A rate-limited "snapshot now" from the local book. A request on an unsynced book is dropped, because the resync snapshot answers it (SPEC-0007 A5 records the handle the code ships). It is never a venue REST resync, so it never goes through the SPEC-0028 gateway, breaker or admission.
>   - *In-process producers (tests and benches only).* S1 keeps vendor producers out of the desktop process, and A1 routes live vendor feeds through the out-of-process gap-G1 host (SPEC-0026), so no production composition hands this accessor's topics to an in-process producer (the A6.1 pump drains it into a sink, a no-op until A4). A test or bench composition drains the accessor and calls the SPEC-0007 entry point directly. Production producers run in the SPEC-0026 host and are reached only through the transport above. Until the A6 broker half and the host bridge land, SPEC-0007 Amendment A4.5 (option 3b: a local snapshot after a rejected `BookDelta`) covers broker-forced resyncs only where a supervisor publishes straight into this broker, which today means tests and benches.
> - **Rejected or deferred options.**
>   - *Option 1(b), reuse `datahub.subscribe`:* rejected. The bridge forwards only `0 → 1` demand, so a newcomer on a live topic is invisible, and forced resyncs stay uncovered.
>   - *Option 2, a materialized book in the broker that synthesizes snapshots for newcomers:* rejected. It would duplicate book-apply semantics with `f64` price keys, which diverges from the SPEC-0007 integer-tick local book with off-tick rejection; the desktop may not link that book (S1). The core `OrderBookSnapshot` has no `truncated` field (`crates/sentinel-core/src/datahub.rs:576-586`), so the broker could not detect a SPEC-0026 top-500 truncated snapshot. The broker would have to trust delta continuity, which §4.2.2 assigns to the producer. It would also need a level cap and §5 RAM accounting.
>   - *Option 3a, a shorter periodic snapshot interval:* optional backstop only. The 60 s default stays. Lowering it to 10 s costs about 6× the recorder's snapshot volume and still leaves up to 10 s of `S`. A host backstop of about 30 s needs a `SupervisorConfig` parameter on the SPEC-0007 venue builders, or a host that builds supervisors through the public adapter constructors and `Supervisor::new`.
>   - *Option 3b, re-snapshot after a rejected delta:* adopted now in SPEC-0007 (Amendment A4.5). It covers neither newcomers (`accept()` stays `Ok`) nor producers behind SPEC-0026.
>   - *Option 4, cheaper delta frames to extend the replay horizon:* rejected. The wire-level variant breaks the frozen §4.2.5 frame (schema message, at most one batch and EOS in every frame), the §4.2.2/§7 rule that each frame schema equals the core schema function (dictionary encoding changes the `DataType`), and the golden `SNF1` fixture shared with `frame.ts`. A cache-internal compaction variant is allowed by the body today, but it gains only about 12-15× horizon (about 13 s at 500 deltas/s), never helps producers that snapshot rarely, moves Arrow encoding into `subscribe_topic`, and rewrites the PR #28 catch-up logic. A6 makes it unnecessary.
> - **Open questions, resolved at sign-off (owner, 2026-12-08; each takes its proposed default).**
>   - *OQ-1 — UI-visible liveness when the broker stops (issue #27 item c1).* A panic while the hub lock is held poisons it for good. `lock()` maps poison to an error and never clears it (`broker.rs:470-475`), so `flush_tick` returns an empty report, `commit_book_flush` returns no sinks, and subscribe, unsubscribe and accept all fail. No frame reaches the WebView, not even an `S` freshness frame, and panels keep their last badge. §4.2.2 requires only that a poisoned lock maps to an error, which holds, and no reachable panic under the hub lock is known. Should SPEC-0006 add a periodic broker heartbeat frame plus a client silence timer in `src/ipc` that downgrades to `S` (a §4.2.4/§4.2.5 amendment, with SPEC-0020 owning the badge rendering)? *Resolved:* no heartbeat. The limit is documented as a *Limit (A6, OQ-1)* paragraph under §4.2.2 "Bounds".
>   - *OQ-2 — Accepted `Status`.* Should an accepted `Status(Stale | Resyncing | Closed)` on a book topic also raise the flag? *Resolved:* no. The producer, or the host that synthesized the status, already owns that resync and publishes its snapshot after it. §4.2.2 "Base wanted" says so.
>   - *OQ-3 — Minimum interval.* *Resolved:* 1 s per topic. A longer interval would lower snapshot load under panel churn but lengthen a newcomer's wait.
> - **Finding outside A6 (§5 accounting; open owner decision, not part of the A6 sign-off).** The book replay cache (`BookReplay`, `broker.rs:218-248`) holds encoded frames of up to `ring.max_bytes()` (655,360 B) per book topic with a frame subscriber, on top of the ring itself. `ring_bytes()` (`broker.rs:538-545`) sums `CoalescingRing::bytes` only, so the §5.5 "bounded ring RAM ≤ 8 MB" assertion does not count replay bytes. Twelve book topics could hold about 7.9 MB of replay alone. *Proposed:* §5.5 states a ceiling that includes replay bytes, either inside the 8 MB or as a separate number. This is an owner decision; no code or spec change until it is made. It is tracked as §8 Q1. **Decided (owner, 2026-12-09): option (b), a separate replay ceiling; see Amendment A7.**
> - **Code sync (2026-12-08).** The broker half was implemented on `feat/spec-0006-a6-base-wanted` (commits `1e85908` and `3699536`, the review round 1 fix). §4.2.2 and §7 describe that code. These points differ from, or add to, the PA-1 wording above:
>   - *Names.* `take_base_requests` is kept as PA-1 named it. The `Notify` is reached through `base_requests_notified()`, and the 1 s window is `pub const BASE_REQUEST_MIN_INTERVAL` (re-exported from `datahub`; written `Duration::from_millis(1_000)` because the freshness guard forbids `from_secs` in `src/datahub`).
>   - *Which topics.* PA-1 said "each book topic". The flag exists only while a book topic has a WebView frame subscriber. In-process `DataHubSubscriber` subscriptions neither raise nor keep it, and non-book topics never raise it.
>   - *Newcomer.* Besides an empty replay cache, a sink that cannot catch up with the replay within the subscribe retry limit (`MAX_SUBSCRIBE_CATCH_UP_PASSES`) is also `awaiting_base` and raises the flag. A replay-cache overflow alone raises nothing; the next newcomer does.
>   - *Forced resyncs.* "Ring overflow" means any ring resync not caused by a `Status(Stale | Resyncing | Closed)` (every such `Status` counts as the producer's resync, whether or not it fits). So a `Status(Live)` that does not fit a book ring's budget raises the flag. So does a `BookSnapshot` that does not fit the ring even after its pending book entries are cleared; `accept()` rejects that snapshot with `Err`. "Poison recovery" is recovery from a poisoned flush lock; a poisoned hub lock stays permanent (OQ-1).
>   - *Reporting consumes the flag.* A request that was reported but not answered is not repeated until something raises the flag again, still at most once per window.
>   - *Wake-ups.* A flag raised outside its window calls `notify_one()` at once, under the hub lock (never blocking). Inside the window, the flush tick wakes once per pending flag when the window ends. If the wall clock goes back to before the last report, the window counts as elapsed; if it steps back into the window after a wake-up, the drain leaves the flag out and re-arms it for a later flush tick.
>   - *Close.* `close()` stores one wake-up, not a permanent signal, so a consumer checks `is_closed()` after every wake-up.
>   - *Teardown.* The rule above applies to the last WebView frame subscriber; the window (last-report instant) survives it.
>   - *Tests.* One test, `a_forced_resync_raises_a_base_request`, covers all three forced-resync paths. Besides the three tests PA-1 named, seven more integration tests (ten in all) and two unit tests pin the rules above (§7).
> - **Implementation.**
>   - *Ordering:* before the SPEC-0026 host is implemented and before the first book widget (SPEC-0021, SPEC-0036).
>   - *Broker half:* `apps/desktop/src-tauri/src/datahub/broker.rs` and `tests/datahub_broker.rs`, inside this Spec's §2 boundary (PA-1 estimated about 40-80 lines; the code adds about 130 lines to `broker.rs` before its unit tests, plus a one-line re-export in `datahub/mod.rs`). The bridge half goes to the desktop host-bridge follow-up.
>   - *Tests (§7 "Base wanted" criterion):* `a_book_newcomer_without_replay_raises_a_base_request` (overflow the replay cache, subscribe a late sink, assert the topic appears once in the drain and existing sinks still receive deltas), `a_forced_resync_raises_a_base_request` (ring overflow, `restore_book_resync`, poison recovery), and `a_base_request_inside_the_window_is_reported_when_it_ends` (with a `ManualClock`: a first late sink's request is drained; the replay cache overflows again; a second late sink joins less than 1 s later; the drain leaves the topic out; after the clock passes the window, a flush tick wakes the `Notify` and the next drain returns the topic exactly once). Once host and bridge exist, one end-to-end test: with the replay cache overflowed, a second panel on a live book topic receives a `BookSnapshot` within one rate-limit window (SPEC-0026 A1 §7).
> - **A6.1 — Base-request pump (the desktop half of the SPEC-0026 A1.1 pre-wire slice; owner approval 2026-12-08/09, relayed by the TECHLEAD).** A6.1 is a sub-item of A6 and takes no amendment number; A4 stays reserved for the desktop host bridge. SPEC-0026 A1.1 records the approval, the pre-flight waiver and the `sentinel_core::shp1` items. A6.1 records only the desktop task. The §4.2 module layout gains `base_request_pump.rs`, and the §4.2.2 *Consumers* bullet and the A6 *In-process producers* bullet now say that the pump, not the A4 bridge, runs the wait-and-drain loop. All three are corrected in place.
>   - *Why now.* A6 makes the broker report base requests, but nothing drains them until the A4 host bridge exists. The pump drains them now into a sink that the A4 desktop host bridge later replaces, so the bridge only has to supply a sink.
>   - *Boundary (inside §2).* `apps/desktop/src-tauri/src/datahub/base_request_pump.rs` (NEW); `src/datahub/mod.rs` (the `pub mod` line, the re-export line and the "frozen layout" doc line); `src/lib.rs` (`setup` spawns the task, and the `build_app` doc comment says so); the tests: `tests/datahub_base_request_pump.rs` (NEW), `tests/common/mod.rs` (gains the shared helpers `small_book_rig() -> (Arc<ManualClock>, DataHubBroker)` and `overflow_replay(&DataHubBroker, &DataHubTopic, &InstrumentKey, u64) -> u64`), `tests/datahub_broker.rs` (drops its private copies of those two helpers and uses the shared ones) and `tests/datahub_freshness.rs` (the scanned-file count of `no_threshold_literal_is_hard_coded_in_datahub` goes from 7 to 8, because that test scans every `datahub/` module and now finds `base_request_pump`). There is no new Tauri command and no `bindings.ts` change. There is no new dependency and no `Cargo.toml` or `Cargo.lock` change. The pump adds no storage or recorder path (owner decision on issue #45). Branch `feat/spec-0006-a6-base-request-pump`, stacked on `feat/spec-0006-a6-base-wanted` (it needs the A6 accessors) until that branch merges.
>   - *Contract (slice-local names, SPEC-0006 A6.1).*
>     - `pub trait BaseRequestSink: Send + Sync + 'static { fn forward(&self, topic: DataHubTopic); }`. Its doc says that the real sink is the SPEC-0006 A4 desktop host bridge (or the dedicated host-bridge Spec), which forwards each topic as `datahub.request_snapshot` over `SHP1` (SPEC-0026 A1; payload `sentinel_core::shp1::DataHubRequestSnapshotDto` from A1.1). `forward` returns at once: it never blocks, never waits on IO, holds no lock beyond the call and never panics (S2). A sink with async work moves the topic into its own bounded queue.
>     - `pub struct NoopBaseRequestSink` (derives `Debug, Default`; `#[must_use] new() -> Self`) is the default sink until A4 exists. It drops each topic and counts it. `#[must_use] forwarded(&self) -> u64` returns the count (an `AtomicU64`, `Relaxed`) for tests and diagnostics.
>     - `pub async fn run_base_request_pump(broker: DataHubBroker, sink: Arc<dyn BaseRequestSink>)` loops: await `broker.base_requests_notified()`; return if `broker.is_closed()` (`close()` stores a single wake-up, so the check follows every wake-up, as the A6 doc requires); otherwise hand every topic of `broker.take_base_requests()` to `sink.forward`. An empty drain is normal (spurious wake-up). The pump never sleeps or polls, and holds no lock across `.await` (the A6 accessors take the hub lock synchronously and release it before they return).
>     - `datahub/mod.rs` re-exports `BaseRequestSink`, `NoopBaseRequestSink` and `run_base_request_pump`, and its "frozen layout" doc line ends with `base_request_pump` (Amendment A6.1).
>     - The module doc of `base_request_pump.rs` cites SPEC-0006 A6.1, says that `setup` installs the `NoopBaseRequestSink` until the A4 bridge exists and that the A4 bridge passes its own sink to the same task, and repeats that the pump adds no storage or recorder path (issue #45).
>     - `setup` in `src/lib.rs` spawns `run_base_request_pump(broker.clone(), Arc::new(NoopBaseRequestSink::new()))` with `tauri::async_runtime::spawn`, next to `broker.run()`. A pre-managed `AppState` (tests) skips `setup` as today, and tests run the pump themselves.
>     - The pump does not use `sentinel_core::shp1` or its `SnapshotRequestGate`: `BASE_REQUEST_MIN_INTERVAL` already limits what the broker reports.
>   - *The A4 bridge replaces the sink.* The A4 bridge (or the dedicated host-bridge Spec) passes its own `BaseRequestSink` to the same task instead of the no-op. The trait, the task and the loop stay unchanged. Until SPEC-0026 serves the op, the no-op stays installed (SPEC-0026 A1.1). *(Updated 2026-12-09, PR #68: A4 is now written; SPEC-0006 A4.5 supplies this sink. Every A4 sub-item in this Spec is written with its prefix, "SPEC-0006 A4.n", and a bare "A4.5" never appears; SPEC-0007 Amendment A4.5 (option 3b) is always cited in full.)*
>   - *Acceptance tests (`tests/datahub_base_request_pump.rs`, `#[tokio::test(start_paused = true)]`, `ManualClock`, synthetic data only; the pump runs in a spawned task with a recording or counting sink).*
>     1. `base_request_pump_forwards_each_drained_topic_once`: the first sink on a fresh book topic reaches the sink once. A replay-cache overflow alone forwards nothing. A late book sink without a usable replay (as in `a_book_newcomer_without_replay_raises_a_base_request`) reaches the sink exactly once more, and later flush ticks add nothing. After `close()` the pump returns.
>     2. `base_request_pump_forwards_a_windowed_request_when_it_ends`: a pump started after the fresh topic's request was cleared by a flushed snapshot sees only an empty drain. A late sink then reaches the sink once. After another overflow, a second late sink 500 ms later (inside the 1 s window) does not reach it, nor does a flush tick 999 ms after the first forward. Once the clock reaches the end of the window (1 s after the first forward), the next flush tick makes the sink get the topic exactly once, with no further subscribe.
>     3. `base_request_pump_stops_when_the_broker_closes`: after `close()` the pump future returns within a bounded timeout, both when the pump was already waiting and when `close()` ran (with a base request pending) before the pump's first await. In the second case nothing is forwarded.
>     4. `noop_base_request_sink_counts_forwarded_topics`: two direct `forward` calls count 2; through the pump, one subscribe on each of three book topics counts 3.
>     5. `tests/bindings_sync.rs` passes unchanged, so `bindings.ts` is unchanged.
>   - *Verification (literal outputs in the handoff).* `cargo test -p sentinel-desktop --locked --test datahub_base_request_pump`, `--test datahub_broker`, `--test datahub_freshness` and `--test bindings_sync`; `cargo clippy -p sentinel-desktop --locked --all-targets -- -D warnings`; `cargo fmt --all -- --check`; `python3 tools/check_deps.py`.
>
> **Amendment A7 (2026-12-09, Architect — book replay RAM ceiling; owner decision on §8 Q1, 2026-12-09: "go with the recommendations"; closes the "Finding outside A6" of Amendment A6; audited against `main` @ `ee25f34`):** §5 item 5 and §7 are corrected in place, and §8 Q1 is marked decided; this block lists every change and why. The code ships in `fix/spec-0006-a7-replay-ram-ceiling`, inside §2.
> - **Numbering.** A1–A6 are taken (A4 is the host bridge, A6 the "base wanted" signal with its sub-item A6.1), so this is A7.
> - **Decision: option (b), a separate replay ceiling.** The §8 Q1 recommendation was "(a) or (b)". (a) does not fit: the §5 test already asserts that 12 book rings take up to 12 × 655,360 B = 7,864,320 B of the 8 MiB (8,388,608 B), so counting replay inside the same 8 MiB would mean halving the ring budget, and with it the replay horizon that issue #32 measured. (b) states what the code already enforces and changes no behaviour.
> - **A7.1 — The replay ceiling (§5 item 5).** Each book topic with a frame subscriber keeps one replay cache (`BookReplay`), bounded by the same `ring.max_bytes()` as its ring: 655,360 B for a book topic (`TopicPolicy` ring capacity 4096 × `ENTRY_BYTE_BUDGET` 160 B). A cache that would pass the bound is emptied, never grown (A6). Replay bytes are accounted as the `capacity()` of each held encoded frame plus `size_of::<EncodedFrame>()`, which is what `BookReplay::append` already sums. For the §5 workload (any 12 topics), replay RAM is therefore **≤ 12 × 655,360 B = 7,864,320 B (≤ 8 MiB)**, a ceiling of its own next to the ring ceiling, and ring plus replay is **≤ 16 MiB**. Rings, replay frames and caps are unchanged.
> - **A7.2 — Accessor.** `DataHubBroker` gains `#[must_use] pub fn replay_bytes(&self) -> usize`, the sum of the accounted bytes of every replay cache right now, next to `ring_bytes()` and with the same poisoned-lock rule (`0`). It is a non-trait method, it is not exposed over IPC, and `bindings.ts` is unchanged. The `ring_bytes()` doc says that it does not count replay and points to `replay_bytes()`.
> - **A7.3 — Tests (§7 "Ring buffer" criterion).** In `tests/datahub_broker.rs`:
>   - `coalesces_500_tps_over_12_topics_at_16_and_8_ms_with_bounded_ram` also asserts `broker.replay_bytes() <= 8 * 1024 * 1024` and `broker.ring_bytes() + broker.replay_bytes() <= 16 * 1024 * 1024` after every tick.
>   - A new test, `replay_ram_is_bounded_per_book_topic_and_in_total`, subscribes a frame sink to 12 book topics, flushes a snapshot and then enough deltas on each that every replay cache reaches its bound at least once, and asserts after every flush that `replay_bytes()` never exceeds 12 × the book `ring_budget_bytes`. It also asserts that `replay_bytes()` is `0` once every sink has left (teardown releases the cache, A5/A6) and that `replay_bytes()` is `0` on a broker with no book sinks.
> - **A7.4 — Boundary of the code PR** (inside §2): `apps/desktop/src-tauri/src/datahub/broker.rs` (the accessor and the `ring_bytes()` doc) and `apps/desktop/src-tauri/tests/datahub_broker.rs`. Nothing else; no dependency or lockfile change.
>
> **Amendment A8 (2026-12-09, Tech Lead relaying owner direction — `IpcError::CredentialRejected`; PR #135 fix round 1):** the owner wants a practical app, so the better behaviour of PR #135 is kept and recorded here. Numbering: A1–A7 are taken, so this is A8.
> - **A8.1 — Error table.** Amendment A4.1.4 said `IpcError` gains exactly one variant, `Host { code }`, and that every unlisted host code becomes `HOST_PROTOCOL`. It now gains a second, `CredentialRejected { reason: String }` (§4.3 `IpcError` table, in place).
> - **A8.2 — Message pass-through, limited to `INVALID_CREDENTIAL`.** The host's `INVALID_CREDENTIAL` error (SPEC-0026 Amendment A3) carries a short static reason, for example "contact email is a placeholder", so KEYS and DES can tell the owner what to fix. The desktop passes that one message through unchanged in meaning, after a filter: printable ASCII only (`' '..='~'`), at most 120 characters. This is the only host code whose message crosses to the WebView; every other code keeps the closed-code rule (never vendor text, a path or a secret). The reason never echoes the stored value (S5).
> - **A8.3 — Used by.** `byok_put_secret` (an invalid SEC contact is refused on save), `request_fundamentals_sync` (sync-time check) and the "Import from PersonalBB" command (a refused row is reported by name, the others still import).
> - **A8.4 — Test.** `missing_or_invalid_sec_contact_is_refused_before_any_request` (`crates/sentinel-host/tests/fundamentals.rs`) covers the absent case (`MISSING_CREDENTIAL`, no request); the present-but-invalid case (`INVALID_CREDENTIAL`, no request) lives in `invalid_sec_contact_is_refused_when_saved_with_the_exact_reason` and `stored_invalid_sec_contact_is_refused_at_sync_with_the_reason`, and the desktop tests cover the filter.

---

## 1. Goal

Implement Sentinel's unified pub/sub **DataHub** and binary IPC bridge across `apps/desktop/src-tauri/` and `apps/desktop/src/ipc/`:

- enforce single-flow canonical topic subscriptions (Rules **S4**, **D1–D5**);
- coalesce high-frequency market ticks inside a bounded Rust ring buffer, flushing every `16 ms` (60 Hz) or `8 ms` (120 Hz);
- expose strictly typed control commands via **`tauri-specta`**;
- carry every analytical time-series or tabular payload over **1,000 rows** exclusively as binary **Apache Arrow IPC**. The Rust encode/decode path for 100,000 OHLCV bars must stay under a hard `< 8.33 ms` ceiling.

The DataHub is S1-clean: it accepts producers only through `sentinel-core` traits and never links `sentinel-providers` (Amendment A1).

---

## 2. Scope & Ownership Boundary

The implementing agent may create or modify **ONLY** the paths listed below, inside an isolated Git Worktree.

This Spec runs in parallel with `SPEC-0007`, which owns `crates/sentinel-providers/src/stream/**`, including the recorder. Touching any file outside this closed list is a blocking violation.

### Authorized Paths (Closed List)
- `apps/desktop/src-tauri/**`. The only exceptions are `icons/**` and the icon-synthesis part of `build.rs`, which stay byte-identical. The subtree covers:
  - `Cargo.toml`, `build.rs` and `tauri.conf.json` (the CSP is unchanged unless a test proves a need);
  - `src/**`, `tests/**`, `benches/**`;
  - `capabilities/**`, only if a capability is required. Tauri regenerates `gen/schemas/**`, but `apps/desktop/src-tauri/gen/` is git-ignored, so nothing under `gen/` is ever committed.
- `apps/desktop/src/ipc/**`. This includes `bindings.ts`, which is generated by `tauri-specta` and never hand-edited, and the colocated `*.test.ts` files.
- `Cargo.lock` *(Amendment A1: ONLY entries caused by `apps/desktop/src-tauri/Cargo.toml`; required because CI runs `--locked`)*

### Protected / Read-Only Paths
- `/AGENTS.md`, `/CLAUDE.md`, `apps/desktop/AGENTS.md`, `crates/*/AGENTS.md`
- `Cargo.toml` (root), `deny.toml`, `rust-toolchain.toml`
- `apps/desktop/package.json`, `apps/desktop/package-lock.json`, `apps/desktop/tsconfig.json`, `apps/desktop/index.html` *(no new npm dependencies: `@tauri-apps/api` ^2.13 is already present)*
- `apps/desktop/src/main.*`, `apps/desktop/src/styles/**`, `apps/desktop/src/shell/**`, `apps/desktop/src/command-bar/**`, `apps/desktop/src/registry/**`, `apps/desktop/src/telemetry/**`, `apps/desktop/src/widgets/**`, `apps/desktop/src/__tests__/**`
- `crates/**` *(all core, storage and providers changes are SPEC-0011 or later amendments)*, `tools/**`
- `docs/architecture/**`, `docs/progress.json`, `docs/history.jsonl`, `docs/progress.html`
- `specs/**`, `.sentinel/**`

> **Worktree, Branch & PR Hygiene (human owner, 2026-12-07):**
> - Create the worktree on `feat/spec-0006-datahub-and-arrow-ipc` from an up-to-date `main` that already contains SPEC-0011.
> - Push the branch to GitHub and open a **draft PR** immediately, before the first substantive commit lands.
> - Commit **and push** often; small, reviewable commits are preferred. CI runs on the PR.
> - Reviews happen on the PR diff. The merge goes through the PR after the human stage-gate.
> - Never commit `docs/progress.*`.
> - Commit `Cargo.lock` only as allowed above.
> - Never run repo-wide formatters.

---

## 3. Out of Scope

- Importing `sentinel-providers`, `sentinel-llm`, `sentinel-extract` or `sentinel-mcp` into `apps/desktop/src-tauri`. The same ban covers any HTTP, WebSocket or DB-driver crate (`reqwest`, `hyper`, `ureq`, `tokio-tungstenite`, `duckdb`, `rusqlite`, `parquet`) and any date-time crate other than `jiff`. All of these are **strictly forbidden by Rule S1**, and `python3 tools/check_deps.py` must pass; storage owns every persistence engine.
- Running live vendor producers, bridging vault secrets into providers, or defining the cross-process ingest protocol. These belong to the out-of-process host / composition root (gap G1, which requires a human ADR). See Amendment A1.
- Implementing external streaming connectors or the recorder (`SPEC-0007`, Wave 3), or global providers (`SPEC-0010`, Wave 4).
- Edits to `src/registry/**`, `src/shell/**`, `src/command-bar/**`, CSS tokens or `main.ts`. The identity-hook plumbing there is SPEC-0011 (§4.5).
- A vault unlock UI or passphrase form (the future `KEYS` surface, cross-spec need X-06-A4-1). *(Amendment A4: the typed commands `vault_unlock`, `byok_put_secret` and their siblings, which forward user input write-only to the SPEC-0026 host, are in scope.)*
- TS-side Arrow decoding, Perspective, and the `DES`, `G`/`GIP` and `QM` widgets (`SPEC-0008`, Wave 4).
- The SQuant worker pool and its desktop host module `src-tauri/src/squant/**` (`SPEC-0009`, `SPEC-0015`).
- Promoting any of the 82 command statuses. This Spec is infrastructure, so no command status moves from `Planned`.

---

## 4. Contracts & Types

### 4.1 Unidirectional Dependency Isolation (Rule S1)

`apps/desktop/src-tauri/Cargo.toml` (package `sentinel-desktop`; `lib` `sentinel_desktop_lib`) MAY depend ONLY on the crates below. Versions are declared inline because the root manifest is protected.

- **Internal:** `sentinel-core`, `sentinel-storage`, `sentinel-squant`. The internal crates are workspace dependencies; `sentinel-squant` is already linked for the boot health check and gets no new use here.
- **Tauri and typed IPC:**
  - `tauri` (workspace, 2.13);
  - `tauri-specta = { version = "=2.0.0-rc.25", features = ["derive", "typescript"] }`;
  - `specta = { version = "=2.0.0-rc.25", features = ["derive"] }`. Enable **no** other specta feature (no time-crate or `serde_json` integration).
  - `specta-typescript = "0.0.12"`
- **Arrow:** `arrow-array`, `arrow-ipc`, `arrow-schema`, each `"60.2.0"`.
- **Time:** `jiff = { version = "1.1", default-features = false, features = ["std"] }`.
- **Runtime:** `tokio = { version = "1.54", features = ["rt", "sync", "time", "macros"] }`, `tracing = "0.1"`.
- **Serialization and errors:** `serde` (workspace), `serde_json` (workspace), `thiserror = "2.0.21"`.
- **Dev-dependencies:** `criterion = "0.8.2"`, `tauri = { workspace = true, features = ["test"] }`, `tempfile = "3"`, and `tokio` with `test-util`.
- **`[[bench]]` entries:** `name = "arrow_ipc_bench"` and `name = "ring_buffer_bench"`, both `harness = false`.
- **Amendment A4 additions (A4.1.5):**
  - `tokio` gains the features `net`, `process` and `io-util`;
  - new: `hmac = "0.13"`, `sha2 = "0.11.3"`, `subtle = "2.6"`, `getrandom = "0.4"`, `zeroize = "1.9"`, `hex = "0.4"`. All are already in `Cargo.lock`.

  None is an HTTP, WebSocket or DB crate.

This list is closed: `[dependencies]`, `[dev-dependencies]` and `[build-dependencies]` of `src-tauri/Cargo.toml` name no crate outside it (the existing `tauri-build` build-dependency stays). Every new dependency must pass the unchanged `deny.toml`. If one cannot, omit it, record it in the handoff `open_risks`, and stop for an Architect amendment. Do NOT edit `deny.toml`.

**Producer injection without importing providers (D2 + S1):**
- `DataHubBroker` implements `sentinel_core::DataHubPublisher` and `sentinel_core::DataHubSubscriber`.
- Because `DataHubPublisher` is not dyn-compatible, the broker exposes `DataHubBroker::publisher(&self) -> BrokerPublisher`.
- `BrokerPublisher` is a cheap `Clone + Send + Sync + 'static` handle that implements `DataHubPublisher`. Any producer that is generic over `P: DataHubPublisher` can be driven with it.
- `BrokerPublisher` also implements the object-safe `sentinel_core::DataHubSink` (SPEC-0011 §4.4.3): `try_publish` never blocks or awaits, calls `envelope.validate()`, and returns `CoreError::Provider` when the broker is closed or the topic ring rejects the envelope. `sentinel_core::SinkPublisher(Arc::new(broker.publisher()))` therefore drives any `P: DataHubPublisher` producer (the gap G1 seam).
- The only producers compiled into the desktop are:
  - `datahub::loopback::LoopbackProducer`: deterministic synthetic quotes and book deltas for tests, benches and `cfg(debug_assertions)` dev mode. It is never active in release builds.
  - The broker's own watchdog, which emits freshness-only frames.

### 4.2 Single DataHub Pub/Sub & Tick-Coalescing Ring Buffer (`src-tauri/src/datahub/`)

Module layout (frozen, so later Specs can make narrow edits): `datahub/mod.rs`, `broker.rs`, `ring_buffer.rs`, `watchdog.rs`, `frame.rs`, `loopback.rs`, `clock.rs`, `base_request_pump.rs` *(Amendment A6.1)*.

#### 4.2.1 Canonical topic enforcement (Rules S4, D1, D2)
- **Subscribe-time validation:** UI subscriptions arrive as strings and are parsed with `sentinel_core::DataHubTopic::from_str`, which accepts the 11 forms of SPEC-0011 §4.4.2:
  - `market:quote:<FIGI>`, `market:book:<FIGI>`, `market:trade:<FIGI>`
  - `macro:pit:<SERIES>`
  - `news:stream:<CHANNEL>`
  - `provider:health:<PROVIDER_ID>`
  - `prediction:book:<venue>:<symbol>`, `prediction:trade:<venue>:<symbol>`
  - `perp:book:<venue>:<symbol>`, `perp:trade:<venue>:<symbol>`, `perp:stats:<venue>:<symbol>`

  Raw vendor symbols on FIGI topics (e.g. `market:quote:AAPL`) and venue topics without a valid `VenueInstrumentKey` (e.g. `perp:book:BTCUSDT`) are rejected with `IpcError::InvalidTopic`, and topic strings over 256 bytes are rejected before parsing.
- **Publish-time validation:** `envelope.topic` is already typed. The broker:
  1. calls `envelope.validate()` (SPEC-0011 §4.4.3), which rejects every payload/topic-family mismatch and every payload instrument that differs from the topic key with `CoreError::InvalidTopic`, and every value violation with `CoreError::InvalidPayload`; and
  2. rejects a `sequence` lower than or equal to the last accepted one for the same `(topic, source_provider)` pair with `CoreError::InvalidTopic`, counted as `dropped_out_of_order`. Producers stamp `sequence` per `(source_provider, topic)` (SPEC-0011 §4.4.3), so two providers on one topic never reject each other.

     *Limit (A5):* the high-water mark lives in the topic's state. When the topic table is full (`MAX_TOPICS` = 4,096 topics), the topic without subscribers that has been silent longest is evicted together with its high-water marks, so the next envelope of each provider on that topic is accepted whatever its `sequence`. A topic with a subscriber is never evicted. If no topic can be evicted, `accept` fails with `CoreError::Provider`.
- **Read-only subscriptions:** a subscription returns a `SubscriptionHandleDto` and read-only frames. Panels never keep parallel caches. A failing `Channel::send` auto-unsubscribes and increments the `channel_failures` counter. Tauri's `Channel::send` does not reliably fail on a reload, nor after the WebView closes for bodies of 1,024 bytes or more, so every subscription also records the label of the WebView that made it. When that WebView starts a page load (`PageLoadEvent::Started`, through the builder's `on_page_load` hook in `build_app`), the broker removes every subscription that WebView owns, with the same teardown and the same counter (A5).
- **Topic policy:** each subscription uses `sentinel_core::TopicPolicy::for_topic(&topic)` (SPEC-0011). The WebView cannot override it.

#### 4.2.2 Bounded tick-coalescing ring buffer (`ring_buffer.rs`)
- **One bounded ring per active `DataHubTopic`,** shared by all of that topic's subscribers and sized by `TopicPolicy::ring_capacity`. Each encoded frame is fanned out to every subscriber's channel.
- **Flush cadence:** one global cadence of **`16 ms`** (default) or **`8 ms`**, set by `set_coalesce_interval_ms`. A topic's effective window is `max(cadence, coalesce_window_ms rounded up to a multiple of the cadence)`; `0` means every cadence tick.
- **Coalescing rules per payload kind (frozen):**
  - *`Quote`:* last value wins per topic within a window, so a flush has at most 1 quote row per topic.
  - *`Trade`:* append. On overflow, follow `drop_oldest`.
  - *`BookDelta`* (on `MarketBook`, `PredictionBook`, `PerpBook`): append in arrival order; deltas are **never** silently coalesced.
  - *`BookSnapshot`:* supersedes every earlier book entry of the topic still in the ring, so a ring holds at most one snapshot followed by the deltas that arrived after it.
  - *`PerpStats`:* last value wins per topic within a window.
  - *`Status`:* last value wins per topic within a window. It feeds the silence clock (§4.2.4).
  - *Resync:* book topics have `drop_oldest = false` (SPEC-0011 §4.4.4). On a book topic, a ring overflow or an accepted `Status` whose `state` is `Stale`, `Resyncing` or `Closed` drops the topic's pending book entries, sets `resyncRequired = true` and forces the badge to `S` until the next accepted `BookSnapshot` is flushed. Venue sequence gaps are detected by the producer (SPEC-0007 §4.1), never by the broker.
- **Base wanted (A6):** a book topic with at least one WebView frame subscriber carries a "base wanted" flag, so its producer learns that a base `BookSnapshot` is needed without waiting for the next periodic snapshot. Non-book topics never raise it, and in-process `DataHubSubscriber` subscriptions neither raise nor keep it.
  - *Raise:* the flag is raised when a book sink joins without a usable replay: the topic's replay cache is empty (never filled, as for the first sink of a fresh topic, or wiped by a replay-cache overflow), or the sink cannot catch up with the replay within the subscribe retry limit (`MAX_SUBSCRIBE_CATCH_UP_PASSES`, 8 passes, because flushes keep appending to it). That sink is marked `awaiting_base` and gets the `S` + `resyncRequired` freshness frame. A replay-cache overflow alone raises nothing; the next newcomer does. The flag is also raised on every resync the broker forces itself: a book-ring overflow (a `BookDelta` or a `Status(Live)` that does not fit the ring's budget, or a `BookSnapshot` that does not fit even after the ring's pending book entries are cleared, which `accept()` rejects with `Err`), `restore_book_resync` (a book frame that could not be encoded), and recovery from a poisoned flush lock. A `Status(Stale | Resyncing | Closed)` that reaches the ring does **not** raise it, although it resyncs the ring, even when it does not fit and `accept()` rejects it: its producer, or the SPEC-0026 host that synthesized it, already owns that resync and publishes its snapshot after it.
  - *Clear:* the flag clears when a flush commits an accepted `BookSnapshot` of the topic, when the topic is reported (*Window*), and at teardown.
  - *Accessor (non-trait, `datahub/broker.rs`; the constant is re-exported from `datahub`):*
    - `#[must_use] pub fn take_base_requests(&self) -> Vec<DataHubTopic>` drains the flags whose window has elapsed, at most one entry per topic, in unspecified order. Reporting consumes the flag: a request that was reported but not answered is not repeated until something raises the flag again.
    - `pub fn base_requests_notified(&self) -> tokio::sync::futures::Notified<'_>` waits on a broker-held `tokio::sync::Notify`, so a consumer loops on `base_requests_notified().await` then `take_base_requests()` without polling. A wake-up that arrives while nobody waits is kept as one stored permit (`notify_one`). Spurious wake-ups are possible, and an empty drain is normal.
    - `pub const BASE_REQUEST_MIN_INTERVAL: std::time::Duration` = 1 s (written `Duration::from_millis(1_000)`, because the freshness guard forbids `from_secs` in `src/datahub`).
    - `publish -> Result`, `DataHubPublisher`, `DataHubSubscriber` and `DataHubSink` are unchanged. The flag is set under the existing hub lock and never blocks (S2, D2).
  - *Window:* a topic is reported at most once per `BASE_REQUEST_MIN_INTERVAL`, measured on the hub's `WallClock` from its last report. A flag raised while the window is open is never dropped: it stays pending, and `take_base_requests()` leaves it out until the window ends. If a flushed `BookSnapshot` clears it first, nothing is reported. If the wall clock goes back to before the last report, the window counts as elapsed.
  - *Wake-ups:* a flag raised outside its topic's window calls `notify_one()` at once, under the hub lock (it never blocks). A flag raised inside the window is woken by the first flush tick (every 8 or 16 ms) that sees the window elapsed, once per pending flag. If the wall clock steps back into the window after that wake-up, the drain leaves the flag out and re-arms it, and a later flush tick wakes again. A consumer that drained an empty list for a topic inside its window is therefore woken once the window ends, without polling and without a second subscribe. `DataHubBroker::close()` also stores one wake-up. It is not a permanent signal, so a consumer checks `DataHubBroker::is_closed()` after every wake-up and stops when it is `true`.
  - *Teardown:* when a topic loses its last WebView frame subscriber (`unsubscribe_topic`, a failed `Channel::send`, or the A5 page-load teardown through `unsubscribe_owner`), its pending flag is cleared and never reported. The topic keeps its last-report instant while its state exists, so a quick re-subscribe still honours the window. Only a topic without subscribers is evicted (§4.2.1); it loses both with its state.
  - *Consumers:* production producers run in the SPEC-0026 host. The A6.1 base-request pump (`datahub/base_request_pump.rs`, spawned by `setup`) runs the wait-and-drain loop above and hands each reported topic to a `BaseRequestSink`. Until the desktop host bridge (SPEC-0006 A4.5) supplies a sink that forwards each topic as `datahub.request_snapshot` (SPEC-0026 A1), the sink is a no-op, so no request reaches a producer. Once that sink exists, the producer answers with a local-book snapshot (SPEC-0007 A5). No production composition hands the accessor's topics to an in-process producer (S1). *(Amendment A6.1.)* Tests and benches drain it and call the SPEC-0007 snapshot-now handle directly (`SnapshotRequests::request_topic`).
- **Bounds:** no unbounded heap growth, and every overflow increments a structured `tracing` counter. `std::sync::Mutex` sections are short and never span `.await` (Clippy `await_holding_lock` is denied). A poisoned lock is mapped to an error; it never panics.

  *Limit (A6, OQ-1):* a panic while the hub lock is held poisons it for good. The broker never clears the poison, so after it no frame reaches the WebView, not even an `S` freshness frame, and panels keep their last badge. There is no broker heartbeat frame and no client silence timer (owner decision, 2026-12-08). No reachable panic under the hub lock is known.
- **Output:** per topic and per flush, one `SNF1` frame per payload kind that has rows, never per-tick DOM/JSON events. Within a flush, frames go out in the order `book_snapshot`, `book_delta`, `trade`, `quote`, `perp_stats`, `status`. Each frame carries one Arrow IPC stream built with the SPEC-0011 builder, whose schema equals the core schema function:

  | `kind` | Builder | Schema |
  | --- | --- | --- |
  | `quote` | `AnalyticalBatch::from_quotes` | `quote_snapshot_arrow_schema()` |
  | `book_delta` | `AnalyticalBatch::from_book_deltas` | `orderbook_delta_arrow_schema()` |
  | `book_snapshot` | `AnalyticalBatch::from_book_snapshot` | `orderbook_snapshot_arrow_schema()` |
  | `trade` | `AnalyticalBatch::from_trades` | `trade_tick_arrow_schema()` |
  | `perp_stats` | `AnalyticalBatch::from_perp_stats` | `perp_stats_arrow_schema()` |
  | `status` | `AnalyticalBatch::from_stream_status` | `stream_status_arrow_schema()` |

  The broker builds no Arrow column by hand.

#### 4.2.3 Clock
`datahub::clock::WallClock` (`Send + Sync`) provides `now() -> jiff::Timestamp`. A `SystemClock` serves production and a `ManualClock` serves tests. Combined with `tokio::time::pause`, this makes every freshness test deterministic.

#### 4.2.4 Freshness watchdog (Rule D5, `watchdog.rs`)
For each topic, the broker keeps (a) the receipt instant (`WallClock::now()` at acceptance) of the last accepted envelope of **any** payload kind, `Status` included (SPEC-0011 §4.4.3), and (b) the delivery delay of the last accepted **data** envelope (any payload except `Status`): `max(0, envelope.received_at_ns − payload.timestamp_ns)`. On every cadence tick, for each topic with subscribers, the watchdog computes:
- `data_age` = that delivery delay (a `Status` envelope never changes it);
- `silence = now − (a)`.

The effective badge is `worst(last accepted envelope.freshness, policy.freshness.classify(data_age, Some(silence)))` (SPEC-0011 §4.4.1). The severity order is `Live < DelayedShort < DelayedEod < Stale`, so silence beyond `silence_stale_after` (30 s for streaming topics) forces `S`, and a vendor-delayed feed (event time ≥ 60 s behind capture) shows `L`. A quiet but healthy stream keeps its small delivery delay and stays `A` as long as its producer's keepalives (SPEC-0007 A2) hold silence under 30 s.

- When the badge changes with no data pending, the watchdog emits a **freshness-only frame**: the `SNF1` header with `kind = "freshness"` and `rows = 0`, plus a zero-row Arrow stream with `stream_status_arrow_schema()`.
- Every new subscription immediately receives one freshness-only frame with the topic's current state. A topic that has never accepted a data envelope (only `Status`, or nothing) has no `data_age` and reports `S` with `updatedAtUtc` = epoch.
- The broker hard-codes no threshold. The 30 s silence and 60 s / 20 min age values come only from `TopicPolicy::for_topic(&topic).freshness`.

#### 4.2.5 Frozen live-frame layout (`frame.rs`, mirrored by `src/ipc/frame.ts`)
```
offset 0   : [u8; 4]  magic  b"SNF1"
offset 4   : u32 LE   header_len   (1..=4096)
offset 8   : header_len bytes UTF-8 JSON = FrameHeaderDto
offset 8+n : Apache Arrow IPC *stream* bytes (schema message, ≤ 1 record batch, EOS)
```
`FrameHeaderDto` is camelCase, specta-exported and holds small control metadata only (never analytical rows):

| Field | Type | Notes |
| --- | --- | --- |
| `topic` | `String` | |
| `kind` | `FrameKindDto` | `"quote" \| "book_delta" \| "book_snapshot" \| "trade" \| "perp_stats" \| "status" \| "freshness"` (§4.2.2, §4.2.4) |
| `seq` | `String` | decimal `sequence` of the last accepted envelope of the topic |
| `code` | `FreshnessCodeDto` | `"A" \| "L" \| "S" \| "*"`, from `FreshnessBadge::symbol()` |
| `sourceProvider` | `String` | |
| `updatedAtUtc` | `String` | RFC 3339 UTC of the newest data-payload `timestamp_ns` (`Status` carries none); epoch if none yet |
| `rows` | `u32` | |
| `dropped` | `u32` | since the previous frame |
| `resyncRequired` | `bool` | |

Frames are delivered through `tauri::ipc::Channel<tauri::ipc::InvokeResponseBody>` using `InvokeResponseBody::Raw(Vec<u8>)`, so the WebView receives an `ArrayBuffer`.

### 4.3 Typed Control Commands via `tauri-specta` (`src-tauri/src/commands/`, `src/ipc/bindings.ts` — Rule S3)

**Frozen module layout:**

| Path | Contents |
| --- | --- |
| `src-tauri/src/lib.rs` | `pub fn run()`, `pub fn build_app<R: tauri::Runtime>(builder: tauri::Builder<R>) -> tauri::Builder<R>` (used by `run()` and by `tauri::test` tests), `pub fn specta_builder() -> tauri_specta::Builder<tauri::Wry>` |
| `src-tauri/src/ipc_error.rs` | The **single** `IpcError` definition. SPEC-0015 later adds exactly one variant here. |
| `src-tauri/src/state.rs` | `AppState` |
| `src-tauri/src/commands/{mod,datahub,identity,storage,workspace,byok,health}.rs` | Command handlers |
| `src-tauri/src/arrow_ipc.rs` | Arrow encode helpers and the JSON guard |

**Handler registration:**
- Every handler is registered once in `tauri::generate_handler!`.
- Control commands are also listed in `tauri_specta::collect_commands!`, and their DTOs derive `serde::{Serialize, Deserialize}` + `specta::Type` with `#[serde(rename_all = "camelCase")]`.
- Binary commands (`subscribe_topic`, `fetch_ohlcv_arrow`, `fetch_macro_pit_arrow`) are listed in `const BINARY_COMMANDS: [&str; 3]`. Their argument DTOs are exported with `specta_builder().typ::<T>()`.
- A test asserts that every handler is either specta-collected or in `BINARY_COMMANDS`.

Commands that take `AppHandle`, `Window` or `Channel` are generic over `R: tauri::Runtime` so `tauri::test::mock_builder()` can drive them. Wire types must contain no `i64`, `u64`, `usize` or `i128`.

**Control commands (specta-typed, in `bindings.ts`):**
- `boot_health() -> BootHealth` *(existing stub migrated to specta; `commands_total: u32`; `layers: [String; 3]` = core, storage, squant)*
- `unsubscribe_topic(handle_id: u32) -> Result<(), IpcError>`
- `set_coalesce_interval_ms(interval_ms: u16) -> Result<(), IpcError>` *(accepts only `8` or `16`; anything else → `IpcError::InvalidCoalesceInterval`)*
- `resolve_identity(query: IdentityQueryDto) -> Result<Option<ResolvedIdentityDto>, IpcError>` *(§4.5)*
- `parse_and_resolve_command(raw_input: String) -> Result<CommandResolutionDto, IpcError>` *(Rust-side parity: `sentinel_core::parse_command_input`, then `resolve_identity` for `Security`; no state change and no undo interaction)*
- `get_storage_health() -> Result<StorageHealthDto, IpcError>`
- `get_workspace_layout(name: String, profile: LayoutProfileDto) -> Result<Option<String>, IpcError>`
- `save_workspace_layout(name: String, profile: LayoutProfileDto, layout_json: String) -> Result<(), IpcError>` *(maps to `StateStore::put_workspace_layout`)*
- `list_byok_metadata() -> Result<Vec<SecretMetadataDto>, IpcError>` *(metadata only, NEVER a decrypted value (Rule S5); `IpcError::VaultLocked` when `AppState` holds no `Vault`. Amendment A4.1.4: it reads the SPEC-0026 host's `vault.list_metadata` once the bridge exists)*
- *Amendment A4:* `host_status`, `vault_unlock`, `vault_lock`, `byok_put_secret`, `byok_delete_secret`, `set_provider_opt_in` (A4.1.4) and `request_ohlcv_sync` (A4.2.1).

**Binary commands (hand-typed wrappers in `src/ipc/`, argument DTOs specta-exported):**
- `subscribe_topic(topic: String, on_frame: Channel<InvokeResponseBody>) -> Result<SubscriptionHandleDto, IpcError>` *(A5: the Rust handler is generic over `R: tauri::Runtime` and also takes the injected `tauri::Webview<R>`, whose label tags the subscription for page-load teardown, §4.2.1; the JS payload is unchanged)*
- `fetch_ohlcv_arrow(args: OhlcvArrowArgs) -> Result<tauri::ipc::Response, IpcError>` *(§4.4)*
- `fetch_macro_pit_arrow(args: MacroPitArrowArgs) -> Result<tauri::ipc::Response, IpcError>` *(§4.4)*

**Frozen DTOs** (all camelCase on the wire; `Option<T>` is `T | null` in `bindings.ts`):

| DTO | Fields / shape |
| --- | --- |
| `SubscriptionHandleDto` | `handleId: u32`, `topic: String` |
| `FreshnessCodeDto` | enum serialized as `"A"`, `"L"`, `"S"`, `"*"` |
| `FrameKindDto` | enum serialized as `"quote"`, `"book_delta"`, `"book_snapshot"`, `"trade"`, `"perp_stats"`, `"status"`, `"freshness"` (§4.2.5) |
| `LayoutProfileDto` | enum serialized as `"16:9"` (`Widescreen`), `"32:9"` (`SuperUltrawide`), mapped to `sentinel_storage::state::LayoutProfile` |
| `StorageHealthDto` | `analyticalReady: bool`, `stateReady: bool`, `vaultUnlocked: bool`, `duckdbMemoryLimitMb: Option<u32>` *(no filesystem paths)* |
| `SecretMetadataDto` | `providerId: String`, `keyName: String`, `updatedAtUtc: String` |
| `IdentityQueryDto` | `symbol: String`, `exchange: Option<String>`, `assetClass: Option<String>` |
| `ResolvedIdentityDto` | `figi: String`, `symbolDisplay: String`, `exchange: Option<String>`, `assetClass: Option<String>`, `resolution: IdentityResolutionDto` (`"canonical_input"` \| `"deterministic_verified"`) |
| `CommandResolutionDto` | internally tagged `#[serde(tag = "kind", rename_all = "snake_case")]` over the newtype structs below |
| `OhlcvArrowArgs` | `figi: String`, `startNs: String`, `endNs: String`, `mode: PriceAdjustmentModeDto` (`"Raw"` \| `"SplitAdjusted"` \| `"TotalReturn"`), `asOfUtc: String` |
| `MacroPitArrowArgs` | `seriesId: String`, `asOfUtc: String`, `includePreliminary: bool` |

`CommandResolutionDto` variants:

| Variant | Fields |
| --- | --- |
| `Security(SecurityResolutionDto)` | `commandCode`, `invokedCode`, `symbol`, `exchange?`, `assetClass?`, `modifier?`, `identity: Option<ResolvedIdentityDto>` |
| `Global(GlobalResolutionDto)` | `commandCode`, `invokedCode`, `modifier?` |

`commandCode` is the canonical `command.code`; `invokedCode` is `ParsedCommand::{Security, Global}::invoked_code` (SPEC-0011 §4.4.8), e.g. `AAPL OWN` → `commandCode: "HDS"`, `invokedCode: "OWN"`.
| `Dot(DotResolutionDto)` | `name`, `args: Vec<String>` |
| `Copilot(CopilotResolutionDto)` | `prefix: "question" \| "slash"`, `query` |

**`IpcError` (single enum, `thiserror` + `Serialize` + `specta::Type`, `#[serde(tag = "kind", content = "detail", rename_all = "snake_case")]`):**

| Variant | Payload |
| --- | --- |
| `InvalidTopic` | `{ topic: String }` |
| `UnknownSubscription` | `{ handle_id: u32 }` |
| `InvalidCoalesceInterval` | `{ interval_ms: u16 }` |
| `InvalidArgument` | `{ field: String, reason: String }` |
| `JsonAnalyticalPayloadForbidden` | `{ rows: u32 }` |
| `AdjustmentUnavailable` | none |
| `NotReady` | `{ component: String }` |
| `VaultLocked` | none |
| `Storage` | `{ code: String }` *(stable variant name of `StorageError` only; details go to `tracing`, never to the WebView, because DuckDB messages may contain paths. Local filesystem paths in these `tracing` warnings are accepted (A5). Whichever Spec first installs a `tracing` subscriber or file sink in the desktop must decide path and user-name redaction for `sentinel::ipc` warnings)* |
| `Internal` | `{ code: String }` |
| `Host` | `{ code: String }` *(Amendment A4.1.4: one closed code set for the SPEC-0026 host bridge; never vendor text, a path or a secret)* |
| `CredentialRejected` | `{ reason: String }` *(Amendment A8: the host refused a credential with `INVALID_CREDENTIAL`; `reason` is the host's short static phrase, printable ASCII, at most 120 characters)* |

Never echo user-typed command text or secret material in an error or a log (S5).

**Bindings generation:**
- `tests/bindings_sync.rs` renders `specta_builder().export_str(...)` (or the equivalent export to a temp file) with `specta_typescript::Typescript::default()` (BigInt behavior left at `Fail`). It asserts byte equality with the committed `apps/desktop/src/ipc/bindings.ts`.
- Writing the file happens only when `SENTINEL_WRITE_BINDINGS=1` is set, so CI never mutates the tree.

**Application state:**
- `AppState` holds:
  - the broker;
  - `tokio::sync::OnceCell<StorageHandles { analytical: AnalyticalStore, state: StateStore }>`;
  - `tokio::sync::RwLock<Option<Vault>>`, always `None` in Wave 3;
  - an optional `Arc<dyn sentinel_core::EntityResolver + Send + Sync>`, `None` in Wave 3;
  - `host: crate::host::HostHandle` (Amendment A4.1.4; `HostHandle::disabled()` until `setup` starts the supervisor).
- **Storage opening:** `setup` opens `StorageConfig::new(app.path().app_data_dir()?)` on `tauri::async_runtime::spawn`. Commands that run before storage is ready return `IpcError::NotReady`.

### 4.4 Binary Apache Arrow IPC Analytical Transport (`src-tauri/src/arrow_ipc.rs`, `src/ipc/arrow_client.ts` — Rules S3, D4)

**Hard anti-JSON guard:**
- Any query or stream result over `sentinel_core::datahub::ARROW_ONLY_ROW_THRESHOLD` (1,000) rows travels only as Arrow IPC stream bytes, through `tauri::ipc::Response::new(bytes)` or an `SNF1` channel frame.
- `arrow_ipc::json_guard(rows: usize) -> Result<(), IpcError>` is called by every JSON-returning command whose result is a collection, including `list_byok_metadata`. Above 1,000 rows it fails deterministically with `IpcError::JsonAnalyticalPayloadForbidden`.
- `AnalyticalBatch` stays non-serializable, as enforced by core.

**`fetch_ohlcv_arrow(args: OhlcvArrowArgs)`:**
1. **Validate inputs:**
   - `Figi::parse(&args.figi)`;
   - `startNs`/`endNs` parse as `i64` from `^-?[0-9]{1,19}$` (otherwise `InvalidArgument`);
   - `start ≤ end`;
   - `asOfUtc` parses as `jiff::Timestamp` (RFC 3339 with `Z` or an explicit offset).
2. **Prune by the knowledge time:** `end = min(end, as_of_ns)`. This is only a pruning bound on the label, which is valid because `known_at_ns > timestamp_ns` (A3). If `as_of < start`, return a schema-only stream.
3. **Read:** call `AnalyticalStore::query_raw_ohlcv_arrow(&figi, start, end, as_of_ns)`. Storage returns only bars with `known_at_ns <= as_of_ns`, the bar's knowable instant: the bar end for intraday bars, and the D3 date-only instant for daily bars. A bar's open or label is never used (Rule D3, A3; SPEC-0003 A2).
4. **Transform:**
   - `Raw`: return as is.
   - `SplitAdjusted` / `TotalReturn`: return `IpcError::AdjustmentUnavailable` until storage exposes `AnalyticalStore::query_corporate_actions(&Figi, as_of: jiff::Timestamp) -> Result<Vec<CorporateActionEvent>, StorageError>` (storage amendment request). After that, convert the batch to bars with `AnalyticalBatch::to_ohlcv_bars` (SPEC-0011 §4.4.5), call `sentinel_core::compute_adjusted_ohlcv(&bars, &actions, mode, as_of)`, then `AnalyticalBatch::from_ohlcv`.
5. **Encode:** call `sentinel_storage::export_batch_to_arrow_ipc` and wrap the result in `tauri::ipc::Response::new`.

**`fetch_macro_pit_arrow(args: MacroPitArrowArgs)`:**
- Builds `PointInTimeQuery { series_id: SeriesId::new(..)?, as_of_date: <parsed asOfUtc>, start_observation: None, end_observation: None, include_preliminary }`.
- `as_of_date` is mandatory (Rule D3); there is no default.
- It then calls `AnalyticalStore::query_macro_pit_arrow` and encodes the result as above.

**Frontend adapter (`apps/desktop/src/ipc/`; files `index.ts`, `bindings.ts`, `datahub_client.ts`, `arrow_client.ts`, `identity.ts`, `frame.ts`):**
- **Exports:** `index.ts` exports exactly `createDataHubClient(): DataHubClient`, which implements `DataHubClient` from `../registry/contracts`, and the optional `resolveIdentity` (§4.5). `bootstrap.ts` discovers both through its existing eager glob; no shell, registry or main file is edited.
- **Construction:**
  - `createDataHubClient()` is pure and lazy: it performs no IPC at construction.
  - It throws `Error("tauri runtime unavailable")` when `isTauri()` from `@tauri-apps/api/core` is `false`. Bootstrap then reports the failure and falls back to the mock (plain `vite dev`, vitest/jsdom).
- **`queryArrowBatch(request: ArrowQueryRequest)`:** switches on the A2 discriminant.
  - `'ohlcv'` calls `invoke<ArrayBuffer>('fetch_ohlcv_arrow', { args: { figi, startNs: startNs.toString(), endNs: endNs.toString(), mode, asOfUtc } })`.
  - `'macro_pit'` calls `invoke<ArrayBuffer>('fetch_macro_pit_arrow', { args: { seriesId, asOfUtc, includePreliminary } })`.
  - The resulting `ArrayBuffer` is returned **as received**: no JSON decoding and no copy, so callers can transfer it (`postMessage(buf, [buf])`, SPEC-0008).
- **`subscribeTopic(topic, onArrowBatch)`:**
  - creates `new Channel<ArrayBuffer>()` and invokes `subscribe_topic`;
  - for each frame, `frame.ts` validates `SNF1`, `header_len` and a known `kind`, decodes the small header with `TextDecoder` + `JSON.parse`, and calls `onArrowBatch(buffer.slice(8 + n), { code, sourceProvider, updatedAtUtc })` (the frozen `FreshnessMeta`; `kind` is not passed on);
  - returns an idempotent async unsubscribe that invokes `unsubscribe_topic`;
  - a malformed frame is dropped and counted through telemetry, never thrown into widget code.
- **`executeControlCommand(name, payload)`:** accepts only names in the exported `CONTROL_COMMANDS` constant, which is identical to the specta-collected list. Any other name, including the binary commands, rejects without invoking.
- **Logging:** zero `console.*` calls; use `getLogger("ipc")` from `../telemetry/logger`. Never log topics containing user text, command input, or any payload content.

### 4.5 Identity-Resolution Hook (D1; no undo entry)

**Rust side (this Spec).** `resolve_identity` never fabricates a FIGI. It resolves in this order and stops at the first hit:
1. If `query.symbol` parses as a valid `Figi`, return `resolution: "canonical_input"`.
2. Else, if `AppState` holds an `EntityResolver`, accept only a mapping for which `VendorTickerMapping::is_trusted()` is true, and return `"deterministic_verified"`.
3. Otherwise return `Ok(None)`.

In Wave 3 there is no resolver, because storage has no instrument or ticker table, so only canonical FIGI input resolves. That is intended. `resolve_identity` is read-only; it touches no layout, undo or panel state.

**TS side (this Spec).** `src/ipc/index.ts` exports:
```ts
export const resolveIdentity: ResolveIdentityFn; // maps IdentityQuery -> invoke('resolve_identity') -> CanonicalIdentity | undefined (null fields omitted for exactOptionalPropertyTypes)
```

**Shapes and plumbing (SPEC-0011, desktop; listed here for traceability and NOT edited by this Spec):**
- `registry/contracts.ts` gains:
  - `IdentityQuery { readonly symbol: string; readonly exchange?: string; readonly assetClass?: string }`;
  - `CanonicalIdentity { readonly figi: string; readonly symbolDisplay: string; readonly exchange?: string; readonly assetClass?: string; readonly resolution: 'canonical_input' | 'deterministic_verified' }`;
  - `type ResolveIdentityFn = (query: IdentityQuery) => Promise<CanonicalIdentity | undefined>`.
- `bootstrap.ts` reads the optional `resolveIdentity` export into `Registry.resolveIdentity?`. An absent export is silent; a non-function export is reported through telemetry.
- On the live path, `Shell.executeInput` opens the panel unresolved: one undo entry, for the open only. It then awaits `resolveIdentity` and applies the result through a new `LayoutManager` method that does **not** call `pushUndo()`.
  - That method also updates `exchange`/`assetClass` (SPEC-0005 reviewer follow-up, `layout.ts:515`) and ticker-group propagation.
  - It is a no-op if the panel was closed or its symbol changed meanwhile.

These names are exactly SPEC-0011 §4.5 (`pickIdentityResolver`, `Registry.resolveIdentity`, `LayoutManager.applyResolvedIdentity`), which is merged before this Spec starts.

---

## 5. Performance & RAM Budget

The budget splits into gated and recorded measurements (Amendment A1).

**1. Rust Arrow path (gate).** `benches/arrow_ipc_bench.rs` (Criterion) covers 100,000 OHLCV bars: 6 columns × 8 bytes = 48 bytes/row, 4.8 MB (≈ 4.58 MiB) of raw columns.
- `ohlcv_100k_encode` measures `AnalyticalBatch::from_ohlcv` plus Arrow IPC stream encoding.
- `ohlcv_100k_roundtrip` adds `arrow_ipc::reader::StreamReader` decoding and a bit-exact fidelity check.
- The median and p95 of `ohlcv_100k_roundtrip` must be **< 8.33 ms** (hard ceiling), with a design target of **~1.83 ms**.
- CI compiles the bench (`--no-run`). The implementer runs it locally and pastes the literal Criterion output into the handoff.

**2. In-process IPC round trip (gate on fidelity, timing recorded).** `tests/ipc_roundtrip.rs` works as follows:
- It seeds a `tempfile` data root with 100,000 bars via `AnalyticalStore::write_raw_ohlcv_parquet`.
- It drives `fetch_ohlcv_arrow` through `tauri::test::mock_builder()` + `build_app` + `tauri::test::get_ipc_response`.
- It asserts the returned bytes decode to the exact input.
- It records the wall time. The DuckDB scan is included, so timing is not gated.

**3. TS adapter (gate).** A vitest test mocks `@tauri-apps/api/core` `invoke` to return a 4.8 MB `ArrayBuffer`. It asserts that `queryArrowBatch` resolves to the **same** object (`toBe`, so zero copy) and that adapter overhead is < 1 ms.

**4. Real WebView transport (recorded, non-gating).** Measure locally with `npm --prefix apps/desktop run tauri dev`: timestamps from `performance.now()` around `queryArrowBatch` for 100,000 bars on the implementer's OS. Report the result in the handoff `open_risks`/perf notes. Headless CI has no WebView, so this cannot be gated.

**5. Ring buffer (gate).** `benches/ring_buffer_bench.rs` runs 500 ticks/s across 12 canonical topics, using the `LoopbackProducer` and `ManualClock`.
- flush cycle p95 must be **< 0.5 ms**;
- bounded ring RAM must be **≤ 8 MB**, asserted in a test from the capacity × entry-size accounting;
- bounded book replay RAM (A7) must be **≤ 7,864,320 B** (12 × 655,360 B, so ≤ 8 MB) as a separate ceiling: each book topic with a frame subscriber keeps at most `ring.max_bytes()` = 655,360 B of replay frames. Ring plus replay is therefore **≤ 15,728,640 B (≤ 16 MB)**. The 12-topic test proves both after every flush tick: `DataHubBroker::replay_bytes()` ≤ 8 MiB and `ring_bytes() + replay_bytes()` ≤ 16 MiB. A second test, `replay_ram_is_bounded_per_book_topic_and_in_total`, saturates 12 book replay caches and asserts `replay_bytes()` ≤ 12 × the book ring budget (A7.3);
- control commands are never dropped (they never queue behind ticks).

**Anti-regression and bundle size:** metrics MUST NOT regress by more than **`+10%`** against the first recorded baseline. Monitor the release binary against the `< 50 MB` operational SLA (bundling stays `active: false`).

---

## 6. Deterministic Verification Commands

Run every command from the worktree root and record literal outputs in `.sentinel/handoff.json` (schema `.sentinel/handoff-template.json`). `.sentinel/handoff.json` is a worktree-local file and is never committed.

```bash
cargo check --workspace --all-targets --locked
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo test --workspace --locked
cargo test -p sentinel-desktop --locked
cargo bench -p sentinel-desktop --no-run --locked
cargo bench -p sentinel-desktop --bench arrow_ipc_bench --locked
cargo bench -p sentinel-desktop --bench ring_buffer_bench --locked
cargo deny check
python3 tools/check_deps.py --self-test
python3 tools/check_deps.py
npm --prefix apps/desktop ci --no-audit --no-fund
npm --prefix apps/desktop run typecheck
npm --prefix apps/desktop run test
npm --prefix apps/desktop run build
python3 -c "import pathlib, re; bad=[str(p) for p in pathlib.Path('apps/desktop/src/ipc').rglob('*.ts') if re.search(r'\bconsole\.(log|debug|info)\s*\(', p.read_text(encoding='utf-8'))]; assert not bad, f'CONSOLE_LOG:{bad}'; print('IPC_NO_CONSOLE_LOG_OK')"
python3 -c "import pathlib, re; bad=[str(p) for p in pathlib.Path('apps/desktop/src/ipc').rglob('*.ts') if re.search(r'\bfetch\s*\(|\bWebSocket\b|XMLHttpRequest', p.read_text(encoding='utf-8'))]; assert not bad, f'NETWORK:{bad}'; print('IPC_NO_NETWORK_OK')"
cargo test -p sentinel-desktop --locked --features test-support --test host_supervisor
cargo clippy -p sentinel-desktop --lib --bins --locked -- -D warnings -F clippy::disallowed_methods
python3 tools/check_w1_writer.py
python3 -c "import pathlib,re; bad=[str(p) for p in pathlib.Path('apps/desktop/src-tauri/src').rglob('*.rs') if re.search(r'\b(ParquetWriter|write_raw_ohlcv\w*|write_corporate_actions\w*|write_macro_vintages\w*|write_extracted_kpis\w*|write_immutable_snapshot)\b', p.read_text(encoding='utf-8'))]; assert not bad, bad; print('DESKTOP_NO_ANALYTICAL_WRITER_OK')"
python3 -c "import pathlib,re; bad=[str(p) for p in pathlib.Path('apps/desktop/src-tauri/src').rglob('*.rs') if re.search(r'\bVault::open\w*|\bput_provider_entitlement\b|\bput_ingestion_job\b', p.read_text(encoding='utf-8'))]; assert not bad, bad; print('DESKTOP_NO_VAULT_OPEN_OK')"
python3 -c "import pathlib,re; fs=[pathlib.Path('apps/desktop/src-tauri/src/lib.rs')]+sorted(pathlib.Path('apps/desktop/src-tauri/src/host').rglob('*.rs')); prod=lambda t: re.split(r'#\[cfg\(feature = \"test-support\"\)\]', re.split(r'#\[cfg\(test\)\]\s*mod tests', t)[0])[0]; bad=[str(f) for f in fs if re.search(r'(?<!fn )with_program\(', prod(f.read_text(encoding='utf-8'))) or 'SENTINEL_HOST' in f.read_text(encoding='utf-8')]; assert not bad, bad; print('DESKTOP_HOST_PROGRAM_FIXED_OK')"
python3 tools/sentinel_progress.py --local
git checkout -- docs/progress.json docs/history.jsonl docs/progress.html 2>/dev/null || true
git diff --name-only origin/main...HEAD
git diff -w --name-only origin/main...HEAD
```

---

## 7. Binary Acceptance Criteria

- [ ] `python3 tools/check_deps.py` (and `--self-test`) exits `0`, proving `sentinel-desktop` has **zero** direct or transitive dependency on `sentinel-providers`, `sentinel-llm`, `sentinel-extract`, `sentinel-mcp` or any HTTP/WS client (`reqwest`, `hyper`, `ureq`, `tokio-tungstenite`, `tungstenite`).
- [ ] The `[dependencies]`, `[dev-dependencies]` and `[build-dependencies]` tables of `src-tauri/Cargo.toml` name only crates listed in §4.1 (plus the existing `tauri-build`); in particular no `duckdb`, `rusqlite` or `parquet`, and `jiff` is the only date-time crate.
- [ ] `DataHubBroker` implements `sentinel_core::DataHubPublisher` + `DataHubSubscriber`. `BrokerPublisher` drives a generic producer in a test, and the same producer driven through `sentinel_core::SinkPublisher(Arc::new(broker.publisher()))` yields identical frames. No file under `apps/desktop/src-tauri` mentions `sentinel_providers`.
- [ ] Broker topic and payload validation: tests prove that `DataHubBroker`:
  - accepts all 11 canonical topic forms of §4.2.1 (including `perp:book:hyperliquid:xyz:TSLA`);
  - rejects `market:quote:AAPL`, `perp:book:BTCUSDT` and a 257-byte topic string with `IpcError::InvalidTopic`;
  - rejects envelopes that fail `MarketTickEnvelope::validate()` (one payload/topic-family mismatch, one key mismatch, one NaN price);
  - rejects a non-increasing `sequence` from the same `source_provider` on a topic, and accepts interleaved increasing sequences from two providers on one topic.
- [ ] Coalescing and resync: tests prove that `DataHubBroker`:
  - applies `TopicPolicy::for_topic`;
  - coalesces 500 tps across 12 topics into `16 ms` / `8 ms` Arrow frames with bounded RAM (rings ≤ 8 MB; book replay ≤ 8 MB as a separate ceiling, so ≤ 16 MB in total; A7), and `replay_ram_is_bounded_per_book_topic_and_in_total` pins the per-topic and total replay bound and its release at teardown (A7.3);
  - keeps last-value-wins for `Quote`, `PerpStats` and `Status`;
  - never coalesces `BookDelta`s, and a `BookSnapshot` supersedes earlier pending book entries;
  - on a book-ring overflow, and on a `Status(Resyncing)`, sets `resyncRequired` + `S` until the next `BookSnapshot` frame;
  - emits one frame per payload kind in the §4.2.2 order, each with the matching `kind` and a schema equal to the §4.2.2 schema function.
- [ ] Base wanted (§4.2.2, A6), with `ManualClock` (and paused `tokio` time where a wake-up is awaited): tests in `tests/datahub_broker.rs` prove that:
  - `a_book_newcomer_without_replay_raises_a_base_request`: the first sink of a fresh book topic raises the flag and wakes `base_requests_notified()`; a replay-cache overflow alone raises nothing; after it, a late book sink wakes the consumer at once and makes the topic appear exactly once in `take_base_requests()`, and existing sinks still receive deltas while the newcomer waits for a base;
  - `a_forced_resync_raises_a_base_request`: a book-ring overflow, `restore_book_resync` (a book frame that cannot be encoded) and recovery from a poisoned flush lock each raise the flag;
  - `a_base_request_inside_the_window_is_reported_when_it_ends`: a first late sink's request is drained; the replay cache overflows again; a second late sink joins 500 ms later and the drain leaves the topic out, with no wake-up; when the clock reaches the end of the window, one flush tick wakes the consumer once and the next drain returns the topic exactly once;
  - `several_book_newcomers_yield_one_base_request_per_topic`, `a_flushed_snapshot_clears_a_pending_base_request`, `an_accepted_status_does_not_raise_a_base_request` (`Stale`, `Resyncing` and `Closed`), `a_non_book_topic_never_raises_a_base_request`, `a_base_request_skipped_after_a_backward_clock_step_is_woken_again`, `close_wakes_a_base_request_consumer` and `the_last_book_sink_leaving_drops_a_pending_base_request` pin the dedup, clear, OQ-2, non-book, backward-clock, close and teardown rules;
  - unit tests in `datahub::broker` pin `BASE_REQUEST_MIN_INTERVAL` = 1 s, the window arithmetic under a backward clock, and that only a book topic with a frame sink raises the flag.
- [ ] Freshness, with `ManualClock` + `tokio::time::pause`: a streaming topic flips to `S` once silence exceeds `silence_stale_after` (30 s), via a freshness-only frame (`kind = "freshness"`, `rows = 0`). A `Status(Live)` envelope every 10 s keeps a topic without data for 5 minutes at `A`. A data envelope with `received_at_ns − timestamp_ns = 61 s` yields `L`. A never-published topic reports `S` with an epoch `updatedAtUtc`. The watchdog's badge function, given a `MacroPit` topic state, yields `*` at every silence (`END_OF_DAY`). No threshold literal is hard-coded in `datahub/`.
- [ ] `SNF1` frames round-trip: a Rust encoder test and a TS `frame.ts` vitest share one golden byte fixture. Malformed frames (bad magic, `header_len` 0 or > 4096, unknown `kind`) are dropped and counted.
- [ ] `tests/bindings_sync.rs` proves `apps/desktop/src/ipc/bindings.ts` is byte-identical to the tauri-specta export, and the bindings compile under `npm --prefix apps/desktop run typecheck`. Every handler is either specta-collected or listed in `BINARY_COMMANDS`, and no wire DTO uses a 64-bit integer.
- [ ] §5.1 Criterion output shows `ohlcv_100k_roundtrip` median and p95 **< 8.33 ms**. §5.2 proves exact numeric fidelity through `tauri::test`, and §5.3 proves zero-copy hand-off. Literal outputs are pasted, and the §5.4 WebView timing is recorded.
- [ ] `fetch_ohlcv_arrow`:
  - returns only bars with `known_at_ns <= asOfUtc`: never a bar that opens before `asOfUtc` but closes after it, and never a daily bar before its D3 date-only instant. The A3 vectors V1–V3 and V5–V7 pass, and storage tests V4 and V6 pass;
  - rejects a malformed `startNs`/`endNs`/`asOfUtc` with `InvalidArgument`;
  - returns `AdjustmentUnavailable` for adjusted modes while storage lacks a corporate-action reader.
- [ ] `fetch_macro_pit_arrow` requires `asOfUtc`.
- [ ] A negative test proves that returning >1,000 analytical rows via JSON fails with `IpcError::JsonAnalyticalPayloadForbidden`.
- [ ] `list_byok_metadata` never exposes plaintext secrets and returns `VaultLocked` when no vault is present.
- [ ] A test that forces a `StorageError` whose message contains the temporary data-root path proves the serialized `IpcError::Storage` does not contain that path.
- [ ] `resolve_identity`:
  - returns `canonical_input` for a valid FIGI;
  - returns `None` for an unknown ticker when no resolver is set;
  - never invents a FIGI;
  - mutates no state.
- [ ] `src/ipc/index.ts` exports `createDataHubClient` (implementing `DataHubClient`) and `resolveIdentity`, which `bootstrap.ts` discovers with zero edits to `src/shell/**`, `src/command-bar/**`, `src/registry/**`, `src/__tests__/**` or `main.*`. Every pre-existing vitest test passes unchanged, with the mock fallback when `isTauri()` is `false`.
- [ ] `executeControlCommand` rejects names outside `CONTROL_COMMANDS`, binary commands included.
- [ ] `parse_and_resolve_command("AAPL OWN")` returns `Security` with `commandCode == "HDS"` and `invokedCode == "OWN"`, and `parse_and_resolve_command("most")` returns `Global` with `invokedCode == "MOST"`.
- [ ] Zero `.unwrap()`, `.expect()`, `println!`, `dbg!` or `console.*` in production code, and `cargo clippy` passes with `await_holding_lock` denied. A `tracing` capture test over `parse_and_resolve_command` and `list_byok_metadata` finds neither the typed command text nor any secret value (S5).
- [ ] All commands in Section 6 exit with code `0`, and literal outputs are recorded in `.sentinel/handoff.json`.
- [ ] `git diff --name-only origin/main...HEAD` contains zero files outside Section 2, and `icons/**` is untouched. Every package added or re-versioned in `Cargo.lock` appears in the output of `cargo tree -p sentinel-desktop -e normal,build,dev --prefix none`.
- [ ] `git diff -w --name-only origin/main...HEAD` lists exactly the same files as `git diff --name-only origin/main...HEAD`, so no file is changed by whitespace or formatting only.

**Stage-gate process checks** (verified online by the Architect and the human owner; not implementer acceptance criteria): the branch was pushed with a draft PR from the start, CI is green on the PR, and the review was done on the PR diff by a clean-context reviewer.

## 8. Open Questions (human owner)

Owner questions for this Spec. An open question keeps its default until the owner decides; a decided one says so and names the amendment that carries it out. The full analysis stays in the amendment block named in the entry; this section is the index. Decided questions are listed where they were decided (A4 "Open questions for the owner", A6 "Open questions, resolved at sign-off") and are not repeated here.

- **Q1 — Does the book replay cache count toward the §5 ring RAM budget?** *(Found during the issue #32 / PA-1 work; full analysis in Amendment A6, "Finding outside A6".)*
  - **The gap.** The book replay cache (`BookReplay` in `datahub/broker.rs`) keeps the encoded frames of a book topic that has a frame subscriber: the last flushed snapshot plus the deltas since then, up to `ring.max_bytes()` (655,360 B) per topic. That memory comes on top of the ring itself. `DataHubBroker::ring_bytes()` sums ring bytes only, so the §5 "bounded ring RAM ≤ 8 MB" assertion never sees replay bytes. Twelve busy book topics could hold about 7.9 MB of replay alone.
  - **Options.** (a) Count replay bytes inside the 8 MB ceiling. (b) Give replay a separate stated ceiling next to the 8 MB.
  - *Recommendation:* (a) or (b): §5 states a ceiling that includes replay bytes, as proposed in A6.
  - *Until decided:* no code or spec change. §5 and `ring_bytes()` stay as they are, so the 8 MB assertion counts ring bytes only.
  - **Decided (owner, 2026-12-09):** go with the recommendation, as option (b). (a) cannot fit, because 12 book rings already take 7,864,320 B of the 8 MiB. Replay gets its own ≤ 8 MB ceiling, ring plus replay is ≤ 16 MB, and `DataHubBroker::replay_bytes()` makes it testable (Amendment A7).
