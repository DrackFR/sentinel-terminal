# SPEC-0026: Composition Host Runtime — Out-of-Process Provider/DataHub Bridge, BYOK Vault Injection & Authenticated Local LLM Gateway IPC

- **Spec ID:** `SPEC-0026`
- **Status:** `Draft` *(Fix Round 1 — PR #6 review findings & Tech Lead binding decisions applied; Amendment A1 — owner-approved "base wanted" transport, 2026-12-08, applied in place; A1.1 — owner-approved pre-wire slice of A1, 2026-12-08/09, the only part of this Spec exempt from the §2 Pre-Flight Gate)*
- **Execution Wave:** `Wave 5b (Pre-Flight for Live Feeds, NASK/MATRIX & Live SPEC-0018 — strictly AFTER SPEC-0011, SPEC-0006, and SPEC-0012 merge; disjoint from Wave 6 SQuant/Extract worktrees)`
- **Model Routing (Implementer):** `Claude Opus 5.5 (high effort)` *(alternate: `Antigravity Gemini 4 Neon`)*
- **Model Routing (Reviewer):** `Antigravity Gemini 4 Neon (clean context)` *(alternate: `Claude Opus 5.5 (high effort)`, clean context, never the implementing session)*
- **Depends On:**
  - **Hard:** `SPEC-0001`, `SPEC-0002`, `SPEC-0003` *(+ Storage Amendments `SA-1`, `SA-7`, `SA-9`; soft `SA-10` in §4.8)*, `SPEC-0004` *(`ProviderRegistry`, `HttpGateway`, `SecretString`, Wave 2 connectors: `Bcb`, `Ibge`, `FredAlfred`, `B3Cotahist`, `Brapi`)*, `SPEC-0006` *(commit `a624fab`, Amendments A1+A2: `DataHubBroker`, `BrokerPublisher`, `DataHubTopic`, `FreshnessPolicy`)*, `SPEC-0011` *(9-member workspace, `sentinel-squant` rename, core `MarketTickPayload` / `DataHubSink` / `MarketTickEnvelope::validate()`, `tools/check_deps.py` 9-row S1 gate with `HTTP_SERVERS` & `WS_CLIENTS`)*, `SPEC-0012` *(+ A1 vault-key `"llm_*"` reconciliation: `LlmGateway`, `CredentialSource`, `UsageSink`, `RoutingConfig`, `EgressPolicy`)*
  - **Optional / Soft (activated cleanly via `crates/sentinel-host/build.rs` when present):** `SPEC-0007` *(real-time streaming connectors & local Zstd/Parquet recorder)*, `SPEC-0010` *(global EOD & filings connectors: EODHD, Tiingo, SEC EDGAR, CVM)*, `SPEC-0025` *(Entity Resolution / "Rosetta Stone": `RosettaService`, `RosettaConfig`, `register_rosetta_providers`, `IdentityLookup`, `IdentityResolution`, `IdentityResolutionPort`, `SharedRosettaIndex` — degrades fail-closed to `CanonicalPassthroughResolver` only when `SPEC-0025` is not compiled in)*
- **Target Subsystem(s):** `crates/sentinel-host` *(new binary + library crate `sentinel-host` / `sentinel_host`; requires Approved Spec / Human ADR sign-off under `/AGENTS.md` §2 Closed Workspace Map)*, `crates/sentinel-core` *(shared std-only `src/shp1.rs` codec/DTOs + single `pub mod shp1;` hunk in `src/lib.rs`)*, root `Cargo.toml` *(`[workspace].members` line only)*, `tools/check_deps.py` *(`sentinel-host` S1 row + 4 self-tests)*
- **Branch / Worktree Convention:** `feat/spec-0026-composition-host-runtime`
- **Architectural References:** `/AGENTS.md`, `docs/architecture/01-data-architecture-and-sources.md`, `docs/architecture/02-engineering-governance-and-ui.md`, `specs/SPEC-0006-datahub-and-arrow-ipc.md` *(commit `a624fab`, Amendments A1+A2)*, `specs/SPEC-0012-llm-gateway-multi-provider-byok.md` *(Gap G1)*, `specs/SPEC-0014-native-mcp-server.md`, `specs/SPEC-0018-squant-ai-assistant.md`, `specs/SPEC-0025-entity-resolution-rosetta-stone.md` *(§4.5–§4.6, CS-5)*
- **Closes Open Risk:** `R2` (`MEDIUM` in `docs/ledger.json`: *"Composition host that injects providers into the DataHub and keys into the LLM gateway is not specced"*) and **Gap G1** referenced by `SPEC-0006`, `SPEC-0007`, `SPEC-0012`, `SPEC-0013`, and `SPEC-0018`.

> **Amendment A1 (2026-12-08, Architect — "base wanted" transport; issue #32 option 1(a); owner sign-off of Proposed Amendment PA-1 on 2026-12-08; cross-reference to SPEC-0006 Amendment A6, which owns the evidence, the decision and the rejected options):** the body is corrected in place (§4.3.4, §4.4.1 item 3, §4.4.2, §4.8 item 4, §7); this block lists every change and why. This Spec had no numbered amendment before: its review rounds are recorded as fix rounds in the Status line. This first owner-approved amendment is therefore numbered A1 and recorded in the blockquote format of SPEC-0006 and SPEC-0007, and the Status line names it. The Spec is still `Draft` and `crates/sentinel-host` does not exist yet, so A1 changes spec text only: the host half ships with the SPEC-0026 implementation, and the desktop half with the SPEC-0006 desktop host-bridge follow-up (§4.8 item 4).
> - **Numbering.** `PA-1` was a provisional proposed-amendment label shared with SPEC-0006 and SPEC-0007. At sign-off it took the next free number of each Spec: A1 here, A6 in SPEC-0006 and A5 in SPEC-0007.
> - **Why a new op.** `HostIngestPublisher::publish` validates and enqueues inside the host (§4.4.1 items 1 and 3), so a desktop broker error never reaches a connector. The desktop `HostDataHubBridge` forwards only `0 → 1` / `1 → 0` topic demand (§4.1 diagram, §4.8 item 4), so a second panel that joins a live book topic is invisible to `DemandTracker` (§4.4.2). Reusing `datahub.subscribe` (option 1(b)) therefore covers neither a newcomer on a live topic nor a forced resync.
> - **New §4.3.4 row.** `datahub.request_snapshot` | `Desktop`, `Admin` | `ControlReq` (JSON) `{ topic }`. It asks the connector that owns a book topic (`MarketBook`, `PredictionBook` or `PerpBook`; parsed with `DataHubTopic::from_str`, ≤ 256 bytes; any other family is an error) for a `BookSnapshot` from its local book. The op is fire-and-forget: the `ControlResp` acknowledges receipt and never waits for the snapshot. A request for a topic with no active demand is ignored and counted. The host rate-limits requests per topic (the SPEC-0006 A6 minimum interval of 1 s, OQ-3, measured from the last request forwarded for that topic). A request that arrives while the topic's window is open is never dropped: it marks the topic pending, and all requests marked inside one window are forwarded as **one** request when the window ends, without waiting for another call. `Squant` gets `FORBIDDEN_ROLE`. The op set in `sentinel_core::shp1` (owned by this Spec) gains the op; frame kinds, the header and `DataHubEnvelope` are unchanged.
> - **Desktop side (the SPEC-0006 desktop host-bridge follow-up, §4.8 item 4).** The SPEC-0006 A6.1 pump loops on the broker's base-wanted accessor (SPEC-0006 §4.2.2, A6), and the bridge supplies its `BaseRequestSink`: the pump awaits `DataHubBroker::base_requests_notified()`, stops if `DataHubBroker::is_closed()`, then calls `take_base_requests()`, and the sink sends one `datahub.request_snapshot` per reported topic. An empty drain is normal. *(Corrected in place by A1.1.)*
> - **Host-internal request (§4.4.1 item 3).** When `HostIngestPublisher` drops a book topic's queued deltas and synthesizes `Status(Resyncing)`, it raises the same request internally for that topic's connector, under the same per-topic rate limit.
> - **Demand stays separate (§4.4.2 note).** `datahub.request_snapshot` never changes a `DemandTracker` ref-count; `DemandTracker` only decides whether a request has an active topic to go to.
> - **Connector response.** The orchestrator routes the request to the connector that owns the topic. A SPEC-0007 connector answers through its snapshot-now handle (SPEC-0007 §4.1, A5): the host keeps the `SnapshotRequests` handle it took with `Supervisor::snapshot_requests()` before `run_until`, and calls `request_topic(&topic)`. The connector publishes a local-book snapshot at its next housekeeping tick (250 ms) once 1 s has passed since that book's last snapshot. It is never a venue REST resync, so no request goes through the SPEC-0028 gateway, breaker or admission. A request on an unsynced book is dropped, because the resync snapshot answers it. A `false` return (the topic is not a book of that supervisor) is counted by the supervisor in `SupervisorStats::snapshot_requests_ignored`. A producer without a local book (a polling adapter) ignores the request and counts it.
> - **Synced with the code (2026-12-08).** PA-1 named only `take_base_requests` "plus a `Notify`" and "the snapshot-now handle". The A6 broker code (`feat/spec-0006-a6-base-wanted`) and the A5 supervisor code (`feat/spec-0007-a5-snapshot-now`) fix the names used here: `base_requests_notified()`, the `is_closed()` check after every wake-up (`close()` stores a single wake-up), `Supervisor::snapshot_requests()` and `SnapshotRequests::request_topic`. The SPEC-0007 handle, not the venue `supervisor()` builders, carries the request, and it drops a request on an unsynced book instead of deferring it.
> - **Acceptance criteria added at sign-off (§7, "Single `SPEC-0006` Producer Seam" item).**
>   - A book ingest-queue overflow that synthesizes `Status(Resyncing)` also delivers exactly one snapshot request to the owning connector.
>   - N `datahub.request_snapshot` calls on one topic inside one window yield one request to the connector, and a call made inside the window that follows a forwarded request is forwarded once that window ends (paused clock), with no further call.
>   - `datahub.request_snapshot` from a `Squant` client returns `FORBIDDEN_ROLE`, and a non-book topic returns an error without reaching a connector.
>   - End to end, once host and bridge exist: with the desktop replay cache overflowed and no snapshot of that book in the previous 1 s, a second panel on a live, synced book topic receives a `BookSnapshot` within one rate-limit window (1 s; the connector answers at its next 250 ms housekeeping tick).
> - **Unchanged.** Sequence re-stamping (§4.4.1 item 2), backpressure for quote topics, and `publish -> Result`.
> - **OQ-1, settled in SPEC-0006 A6 (issue #27 item c1).** The owner chose no broker heartbeat frame and no client silence timer; SPEC-0006 §4.2.2 documents the limit. The host `Heartbeat` frame (§4.3.3) reports host liveness only and does not stand in for one.
> - **A1.1 — Pre-wire slice of the A1 transport (owner approval 2026-12-08/09, relayed by the TECHLEAD: the owner chose to bring a pre-wire slice of A1 forward; Architect text 2026-12-09).** The SPEC-0006 A6 broker half and the SPEC-0007 A5 producer half exist as code, but the transport between them needs the host, which the §2 Pre-Flight Gate blocks. A1.1 lands the parts of the transport that need no host now: the op's payload, its validation, the role check and the per-topic rate limiter, as pure `sentinel-core` code. Its desktop half is SPEC-0006 A6.1, a task that drains the broker into a replaceable sink. The host and the desktop host bridge wire these items in later, without renaming anything.
>   - *Numbering.* A1.1 is a sub-item of A1 and takes no amendment number. A2 is reserved for the TECHLEAD's Proposed Amendment PA-2 (milestone split, branch `docs/wave5-real-data-unblock`), whose text already refers to this slice as "A1.1". The desktop half is a sub-item of SPEC-0006 A6 (A6.1); SPEC-0006 A4 stays reserved for the desktop host bridge.
>   - *Pre-Flight Gate waiver (exactly these items).* The §2 Pre-Flight Gate is waived for the items in the names table below, their private helpers and their `#[cfg(test)]` unit tests (see *Authorized paths*), written in `crates/sentinel-core/src/shp1.rs`, and for the single `pub mod shp1;` line in `crates/sentinel-core/src/lib.rs`. It is waived for nothing else; the §2 gate text and the Status line point to this exception, in place. The slice needs none of the gate items: it creates no crate and changes no `Cargo.toml`, `Cargo.lock`, `tools/check_deps.py`, `/AGENTS.md` or `crates/*/AGENTS.md`. **The rest of this Spec stays BLOCKED**, including the rest of `shp1.rs`: the header, `FrameKind`, binary-secret framing, handshake messages, `ControlRequest`, `ControlResponse`, `ErrorPayload`, the other DTOs and the golden fixtures.
>   - *Authorized paths (closed list).*
>     - `crates/sentinel-core/src/shp1.rs` (NEW): only the items in the names table, their private helpers (the per-topic state struct `TopicGateState { last_forwarded: Instant, pending: bool }` and `fn window_end(Instant, Duration) -> Option<Instant>`, both private) and their `#[cfg(test)]` unit tests. The tests may hold a minimal test-only JSON serializer, because `sentinel-core` has no JSON dependency and the slice adds none.
>     - `crates/sentinel-core/src/lib.rs`: only the line `pub mod shp1;`, after `pub mod registry;` (alphabetical order). The module list in the crate doc comment is not edited (§2 single-line rule).
>     - Branch `feat/spec-0026-a1-1-shp1-prewire`, from `main`. Routing as in the header. The desktop half (SPEC-0006 A6.1) is on its own branch inside SPEC-0006 §2. The two branches share no file and either can merge first.
>   - *Verbatim-names rule.* Every name that §4.3, §4.3.2, §4.3.3 or §4.3.4 defines is copied exactly: identifiers, variants, serde strings, op names and error codes. Where the slice needs a name the Spec does not define, it uses the slice-local name from the table below and says so in the item's doc comment ("slice-local name, SPEC-0026 A1.1"). It invents nothing else. **SPEC-0026 M1 (or the body, if PA-2 is not signed off) completes the `SHP1` codec in this same file around these items. It does not rename, re-shape or remove any of them.** The module doc comment of `shp1.rs` says: "Items here are owned by the SPEC-0026 A1.1 pre-wire slice; SPEC-0026 M1 completes the SHP1 codec in this file around them, unchanged."
>   - *Crate rules.* std plus the crate's existing `serde` and `thiserror` only (§4.3.3, `crates/sentinel-core/AGENTS.md`). No `tokio`, no IO, and no clock read (`Instant::now`, `SystemTime`) outside `#[cfg(test)]`. No new dependency. S2: no `.unwrap()`, `.expect()` or panic on any input. `Instant + Duration` is computed with `checked_add`.
>   - *Names (the implementer follows this table exactly).*
>
>     | Name | Kind | Source |
>     |---|---|---|
>     | `sentinel_core::shp1` | module | §4.3 and §4.3.3 ("re-exported via `pub mod shp1;`") |
>     | `ClientRole` with variants `Desktop`, `Squant`, `Admin` | `pub enum`; derives `Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize` | §4.3.4 heading and matrix (`ClientRole::Desktop`, `ClientRole::Squant` in §4.1, §4.5.2) |
>     | `"desktop"`, `"squant"`, `"admin"` | serde strings of `ClientRole` (`#[serde(rename_all = "lowercase")]`) | §4.3.2 message 1 (`client_role: "desktop" \| "squant" \| "admin"`) |
>     | `FORBIDDEN_ROLE` | `pub const FORBIDDEN_ROLE: &str = "FORBIDDEN_ROLE";` | §4.3.4 (`FrameKind::Error { code: "FORBIDDEN_ROLE", ... }`) |
>     | `"datahub.request_snapshot"` | op string | §4.3.4 row (A1) |
>     | `{ "topic": <string> }` | JSON payload of the op: one field, `topic` | §4.3.4 row (`ControlReq` (JSON) `{ topic }`) |
>     | `DataHubTopic::from_str`; `MarketBook`, `PredictionBook`, `PerpBook`; ≤ 256 bytes | validation rule | §4.3.4 row (A1) |
>     | `CoreError::InvalidTopic` | validation error | §4.3.3 item 1 (`Shp1Header::decode` returns `CoreError`); existing `crate::error::CoreError::InvalidTopic`, as `DataHubTopic::from_str` returns it |
>     | `OP_DATAHUB_REQUEST_SNAPSHOT` | `pub const OP_DATAHUB_REQUEST_SNAPSHOT: &str = "datahub.request_snapshot";` | slice-local name (the Spec names no op constant and no op-set type) |
>     | `SHP1_MAX_TOPIC_BYTES` | `pub const SHP1_MAX_TOPIC_BYTES: usize = 256;` | slice-local name, `SHP1_` prefix as in `SHP1_MAX_BOOK_SNAPSHOT_LEVELS_PER_SIDE` (§4.3.3 item 3); value from §4.3.4 |
>     | `DataHubRequestSnapshotDto { pub topic: String }` | payload DTO; derives `Debug, Clone, PartialEq, Eq, Serialize, Deserialize`; no serde attributes | slice-local name, `*Dto` suffix as in §4.3.3 item 5; shape from §4.3.4 |
>     | `DataHubRequestSnapshotDto::validate(&self) -> Result<DataHubTopic, CoreError>` | validation (rule below) | slice-local name; rule from §4.3.4 |
>     | `impl From<&DataHubTopic> for DataHubRequestSnapshotDto` | payload from a topic (`topic.to_string()`) | slice-local |
>     | `authorize_request_snapshot(role: ClientRole) -> Result<(), &'static str>` | role check; `Err(FORBIDDEN_ROLE)` for `Squant` | slice-local name; roles from §4.3.4 |
>     | `SNAPSHOT_REQUEST_MIN_INTERVAL` | `pub const SNAPSHOT_REQUEST_MIN_INTERVAL: Duration = Duration::from_millis(1_000);` | slice-local name; value from §4.3.4 and SPEC-0006 A6 OQ-3. It equals the desktop's `BASE_REQUEST_MIN_INTERVAL`, which `sentinel-core` cannot import (S1) |
>     | `SnapshotRequestGate` | `pub struct`, derives `Debug`; per-topic rate limiter (semantics below); `new`, `next_due`, `len` and `is_empty` are `#[must_use]` | slice-local name (PA-2 and the draft desktop host-bridge text already use it) |
>     | `SnapshotRequestDecision` with variants `Forward`, `Pending` | return type of `SnapshotRequestGate::request`; derives `Debug, Clone, Copy, PartialEq, Eq` | slice-local |
>
>   - *Validation (normative).* `DataHubRequestSnapshotDto::validate` checks in this order:
>     1. `topic.len() > SHP1_MAX_TOPIC_BYTES` returns `CoreError::InvalidTopic("<topic longer than 256 bytes>".to_owned())`, so the error never echoes more than 256 bytes of caller input.
>     2. A `DataHubTopic::from_str(&topic)` failure returns that `CoreError::InvalidTopic`.
>     3. A parsed topic that is not `MarketBook`, `PredictionBook` or `PerpBook` returns `CoreError::InvalidTopic(topic.clone())`.
>     4. Otherwise it returns the parsed `DataHubTopic`.
>
>     `authorize_request_snapshot` returns `Ok(())` for `Desktop` and `Admin` and `Err(FORBIDDEN_ROLE)` for `Squant`. The host (M2 wiring) calls it before `validate`, so a `Squant` caller gets `FORBIDDEN_ROLE` without the handler running (§4.3.4).
>   - *`SnapshotRequestGate` (normative; the A1 rate-limit rule as a pure type).* One gate holds per-topic state keyed by `DataHubTopic` (`HashMap`). The caller passes the current `std::time::Instant` to every call that needs time. The gate reads no clock, spawns nothing and never blocks.
>     - `SnapshotRequestGate::new(min_interval: Duration) -> Self`. Production uses `SNAPSHOT_REQUEST_MIN_INTERVAL` (1 s, OQ-3).
>     - `request(&mut self, topic: &DataHubTopic, now: Instant) -> SnapshotRequestDecision`. A topic's window is measured from the last request **forwarded** for that topic. If the topic has no forwarded request, or `now >= last_forwarded + min_interval`, the request is forwarded: the call returns `Forward`, records `now` as the topic's last forward and clears its pending mark. Otherwise the request is **never dropped**: it marks the topic pending and returns `Pending`. More requests in the same window also return `Pending` and change nothing. A request that arrives after the window has ended but before `take_due` runs (the caller's timer fired late) returns `Forward` and clears the pending mark, so that window still yields exactly **one** forward.
>     - `take_due(&mut self, now: Instant) -> Vec<DataHubTopic>`. Returns every pending topic whose window has ended (`now >= last_forwarded + min_interval`), once each: all requests that marked a topic in one window become **one** forwarded request. Each returned topic counts as forwarded at `now` and is no longer pending. Order is unspecified.
>     - `next_due(&self) -> Option<Instant>`. The earliest instant at which `take_due` returns a topic, or `None` when no pending topic has a representable window end (nothing is pending, or only topics with an unrepresentable window are). The caller waits until that instant and calls `take_due`, so a pending request is forwarded when its window ends, **without waiting for another call**.
>     - `forget(&mut self, topic: &DataHubTopic) -> bool`. Removes the topic's state, including a pending mark, and returns whether it had any. The host calls it when the topic's demand ends (`DemandTracker` `1 → 0`): a request for a topic without demand is ignored (A1).
>     - `len(&self) -> usize` and `is_empty(&self) -> bool`. Number of topics with state, for tests and diagnostics.
>     - *Bounded memory.* `take_due` also removes every topic that is not pending and whose window has ended. That state cannot change a later decision, because a new request on such a topic is forwarded at once. After `take_due(now)` the gate therefore holds only pending topics and topics forwarded less than `min_interval` before `now` (or with an unrepresentable window). `forget` removes any of them.
>     - *Unrepresentable window.* If `last_forwarded + min_interval` overflows (`checked_add` returns `None`), that topic's window never ends: `request` returns `Pending`, `take_due` never returns it and `next_due` ignores it. Only `forget` clears it. No call panics.
>     - *Time going backwards.* An `Instant` earlier than a topic's last forward (a caller mixing clocks or reordering calls) never ends that window early and never moves it back: `request` returns `Pending` and `take_due` skips the topic until `now` reaches `last_forwarded + min_interval`. A topic's last forward therefore never decreases.
>     - *Users.* The host (M2 wiring, §4.4.1 item 3 and §4.4.2) puts every `datahub.request_snapshot` and every host-internal request for a topic through one gate, after the role check, validation and the active-demand check. It sends each `Forward` and each `take_due` topic to the owning connector. The desktop pump (SPEC-0006 A6.1) does not use the gate, because the broker's `BASE_REQUEST_MIN_INTERVAL` already limits what it drains.
>   - *Desktop half (SPEC-0006 A6.1, inside SPEC-0006 §2).* A task awaits `DataHubBroker::base_requests_notified()`, returns once `is_closed()` is true, drains `take_base_requests()` and hands each topic to a `BaseRequestSink`. Until SPEC-0006 A4 exists, the sink is a no-op that counts topics. The SPEC-0006 desktop host bridge (A4 or a dedicated Spec) replaces it with a sink that sends each topic as `datahub.request_snapshot` over `SHP1`, built with `DataHubRequestSnapshotDto` from this slice. SPEC-0006 A6.1 owns that contract. Because the pump, not the bridge, runs the wait-and-drain loop, A1's *Desktop side* bullet and §4.8 item 4 are corrected in place: the bridge supplies the sink.
>   - *Not in the slice.* Each of these is left to M1/M2 and gets no name here:
>     - the `SHP1` header and `FrameKind`;
>     - `ControlRequest`, `ControlResponse` and the op-set type (the Spec names them but defines no fields);
>     - `ErrorPayload` and the body of the acknowledging `ControlResp`;
>     - the wire error code for an invalid or non-book topic (the Spec defines none; the host maps `CoreError::InvalidTopic` to the code M1 chooses);
>     - the counter for requests on topics without demand;
>     - `ClientRole` helpers such as the `role_str` of the handshake MAC (§4.3.2). M1 may add helpers but never changes the serde strings;
>     - any IO, and any storage or recorder path. The slice persists nothing (owner decision on issue #45: no code path may persist Kalshi data).
>   - *Acceptance tests (unit tests in `shp1.rs`; gate tests take one `Instant` base, read once with `Instant::now()` inside `#[cfg(test)]`, and add offsets).*
>     1. `client_role_serde_strings_match_the_handshake`: `Desktop`, `Squant` and `Admin` serialize to `"desktop"`, `"squant"` and `"admin"` and round-trip. `"Desktop"` and `"root"` fail to deserialize.
>     2. `request_snapshot_constants_match_the_spec`: `OP_DATAHUB_REQUEST_SNAPSHOT == "datahub.request_snapshot"`, `FORBIDDEN_ROLE == "FORBIDDEN_ROLE"`, `SHP1_MAX_TOPIC_BYTES == 256` and `SNAPSHOT_REQUEST_MIN_INTERVAL == Duration::from_millis(1_000)`.
>     3. `request_snapshot_dto_json_is_topic_only`: a `market:book:<FIGI>` payload serializes to exactly `{"topic":"market:book:<FIGI>"}` (test-only serializer) and deserializes back from a one-field map. `From<&DataHubTopic>` gives the same payload, and `validate` on it returns the same topic.
>     4. `request_snapshot_accepts_the_three_book_families`: valid `market:book:`, `prediction:book:` and `perp:book:` topics (including a `perp:book:hyperliquid:xyz:<SYMBOL>` topic) return the parsed topic.
>     5. `request_snapshot_rejects_every_non_book_family`: one valid topic of every other `DataHubTopic` variant returns `CoreError::InvalidTopic(<that topic>)`. An exhaustive `match` checks that each non-book variant is covered exactly once.
>     6. `request_snapshot_rejects_malformed_and_raw_vendor_topics`: `""`, `market:book`, `market:book:AAPL` and `foo:bar:baz` return `CoreError::InvalidTopic`.
>     7. `request_snapshot_rejects_a_topic_over_256_bytes`: a 257-byte topic returns `CoreError::InvalidTopic` whose text (and `Display`) does not contain the input. Its 256-byte prefix is within the limit and reaches `from_str`, whose `InvalidTopic` echoes it.
>     8. `only_desktop_and_admin_may_request_snapshots`: `Desktop` and `Admin` return `Ok(())`, and `Squant` returns `Err(FORBIDDEN_ROLE)`.
>     9. `gate_forwards_the_first_request_at_once`: an empty gate returns `Forward` for the first request; then `len() == 1` and `next_due()` is `None`.
>     10. `gate_merges_requests_in_one_window_into_one`: `Forward` at t0, then five requests in (t0, t0 + 1 s) return `Pending`. `take_due(t0 + 999 ms)` is empty, `take_due(t0 + 1 s)` returns the topic once, and `take_due(t0 + 2 s)` is empty.
>     11. `gate_forwards_a_pending_topic_when_the_window_ends_without_another_request`: after `Forward` at t0 and `Pending` at t0 + 300 ms, `next_due()` is `Some(t0 + 1 s)`, `take_due` at that instant returns the topic and `next_due()` is then `None`. A request at t0 + 1.5 s is then `Pending` (the window runs from the forward at t0 + 1 s): `next_due()` is `Some(t0 + 2 s)`, `take_due(t0 + 1.999 s)` is empty and `take_due(t0 + 2 s)` returns the topic.
>     12. `gate_merges_a_late_request_with_the_pending_mark_into_one_forward`: `Forward` at t0, `Pending` at t0 + 300 ms, then a request at t0 + 1.2 s (before any `take_due`) returns `Forward`. `next_due()` is `None`, and `take_due` at t0 + 1.2 s and at t0 + 2.2 s is empty.
>     13. `gate_measures_the_window_from_the_last_forward`: `Forward` at t0, `Forward` at t0 + 1 s (inclusive bound), `Pending` at t0 + 1.999 s, and `next_due()` is `Some(t0 + 2 s)`.
>     14. `gate_keeps_topics_independent`: topic A is `Pending` at t0 + 100 ms after its `Forward` at t0; topic B still gets `Forward` at t0 + 500 ms and is `Pending` at t0 + 600 ms. `take_due(t0 + 1 s)` returns only A, `take_due(t0 + 1.5 s)` returns only B, and `next_due()` follows (t0 + 1 s, t0 + 1.5 s, then `None`).
>     15. `gate_forget_drops_pending_state`: after `forget` on a pending topic, `take_due` is empty, `next_due()` is `None` and the gate is empty. `forget` returns `true`, then `false`. A new request on the forgotten topic returns `Forward`.
>     16. `gate_take_due_prunes_idle_topics`: after `Forward` on 100 topics at t0, `take_due(t0 + 999 ms)` is empty and keeps all 100; `take_due(t0 + 1 s)` is empty and leaves `len() == 0`.
>     17. `gate_with_an_unrepresentable_window_never_panics`: with `new(Duration::MAX)`, the first request returns `Forward`, the second `Pending`, `take_due` is empty, `next_due()` is `None`, `len() == 1`, and `forget` returns `true`.
>     18. `gate_never_moves_a_window_back_when_time_goes_backwards`: with t0 set 10 s after `Instant::now()` (so t0 − 5 s is representable) and `Forward` at t0, a request at t0 − 5 s returns `Pending` and `take_due(t0 − 5 s)` is empty. `next_due()` stays `Some(t0 + 1 s)`, and `take_due(t0 + 1 s)` returns the topic.
>   - *Verification (literal outputs in the handoff).* `cargo test -p sentinel-core --locked --lib shp1`, `cargo clippy -p sentinel-core --locked --all-targets -- -D warnings`, `cargo fmt --all -- --check`, `python3 tools/check_deps.py`, and `git diff --name-only origin/main...HEAD`. The last must list exactly `crates/sentinel-core/src/lib.rs` (one added line) and `crates/sentinel-core/src/shp1.rs`.

---

## 1. Goal

Deliver **`crates/sentinel-host`** (`sentinel-host`) together with the shared std-only **`sentinel_core::shp1`** wire codec, Sentinel's single out-of-process **Composition Host Runtime** that cleanly bridges local persistence (`sentinel-storage`), external data ingestion (`sentinel-providers`), entity resolution (`SPEC-0025`), and the multi-provider LLM gateway (`sentinel-llm`) **without violating Rule S1 or Rule S5**:

- `apps/desktop/src-tauri` (`sentinel-desktop`) stays **100% free** of `sentinel-providers`, `sentinel-llm`, and every HTTP/WebSocket client crate (`reqwest`, `hyper`, `ureq`, `tokio-tungstenite`);
- `crates/sentinel-providers` and `crates/sentinel-llm` stay **100% free** of `sentinel-storage` and database drivers;
- `sentinel-host` is the **sole holder of the unlocked AES-256-GCM BYOK `Vault`**, injecting zeroize-on-drop credentials per call into `sentinel-providers` connectors, `SPEC-0025`'s `RosettaService`, and `sentinel-llm`'s `LlmGateway`, while guaranteeing decrypted keys **never** leave `sentinel-host` outbound over IPC, never enter `apps/desktop` WebView or `sentinel-squant` Python worker environments, and never appear in logs (with an explicit Rule S5 **write-only inbound** exception for `vault.unlock` and `vault.put_secret` using zeroized binary payloads, §4.3.3);
- live vendor envelopes flow into `apps/desktop`'s `DataHubBroker` strictly through `SPEC-0006`'s frozen **`BrokerPublisher` / `DataHubPublisher` seam** over an authenticated, OS-native local IPC protocol (**`SHP1`** over Windows Named Pipes / Unix Domain Sockets — never TCP/HTTP), with monotonic cross-restart sequence re-stamping and zero parallel broker or second injection path;
- host health, provider health, credential status, and `DataReady` notifications travel exclusively as **`SHP1` control frames** (`FrameKind::Heartbeat` and `FrameKind::HostEvent`), honoring `SPEC-0011` §4.4.3's rule that no `MarketTickPayload` is valid on `DataHubTopic::ProviderHealth`;
- `apps/desktop` (AI cockpit) and `sentinel-squant` (`SPEC-0018` `GatewayIpcClient` and `sq.ai` broker) consume `LlmGateway` through the same local authenticated IPC endpoint under host-enforced egress policies, per-client rate/micro-USD budgets (persisted across restarts), and an append-only audit trail.

When complete, `sentinel-host` boots in **supervised** mode (Windows, Linux, macOS desktop child) and **standalone daemon** mode (Unix-only in v1), passes full offline integration suites (mutual-auth handshake, demand-driven provider ingestion into a `SPEC-0006`-faithful broker double, kill/restart sequence continuity, Parquet persistence, Rosetta Stone orchestration, vaulted LLM streaming/structured calls, `sq.ai` RBAC isolation, `stdin` EOF cleanup, secret-redaction scans) with zero live network calls, and satisfies `python3 tools/check_deps.py` (10 members, 34 self-test cases) and `cargo deny check`.

---

## 2. Scope & Ownership Boundary

`SPEC-0026` runs **strictly after `SPEC-0011` merges**. It creates `crates/sentinel-host/` from scratch and lands its own atomic root `Cargo.toml` member line, `tools/check_deps.py` S1 row + self-tests, member-only `Cargo.lock` sync, and shared std-only `crates/sentinel-core/src/shp1.rs` module. The implementing agent is authorized to create or modify **ONLY** the paths listed below inside an isolated Git Worktree. Touching any unlisted file is a blocking violation.

### Authorized Paths (Closed List)
- `crates/sentinel-host/Cargo.toml`
- `crates/sentinel-host/build.rs` *(conditional cfg probe for `sentinel_has_stream`, `sentinel_has_global`, and `sentinel_has_rosetta`, mirroring `crates/sentinel-providers/build.rs`)*
- `crates/sentinel-host/src/**` *(library `sentinel_host` + binary `src/main.rs`)*
- `crates/sentinel-host/config/**` *(`default_host.toml`)*
- `crates/sentinel-host/tests/**` *(offline integration, mutual-auth, DataHub bridge, crash/restart sequence continuity, Rosetta orchestration, LLM IPC, RBAC, redaction, golden `SHP1` wire fixtures)*
- `crates/sentinel-host/benches/**` *(`host_ipc_bench.rs`)*
- `crates/sentinel-core/src/shp1.rs` *(NEW, std-only + existing core `serde` only — ZERO new dependencies in `crates/sentinel-core/Cargo.toml` — shared `SHP1` 20-byte frame codec, binary-secret frame codec, mirror wire DTOs, Rule S3 `BookSnapshot` cap, and golden byte fixtures consumed by `sentinel-host`, `sentinel-desktop`, and `sentinel-squant`)*
- `crates/sentinel-core/src/lib.rs` *(narrow single-line hunk ONLY: `pub mod shp1;`)*
- `Cargo.toml` *(root — narrow single-line hunk ONLY: add `"crates/sentinel-host"` to `[workspace].members`; MUST NOT add `sentinel-host` to `[workspace.dependencies]`)*
- `tools/check_deps.py` *(add `"sentinel-host"` to `WORKSPACE_CRATES`, add the `RULES["sentinel-host"]` row reusing `SPEC-0011`'s `HTTP_SERVERS`, add self-test cases 31–34, update the docstring table, and update output counts to `CHECK_DEPS_SELF_TEST_OK 34 cases` and `CHECK_DEPS_OK 10 workspace members satisfy Rule S1 (direct + transitive)`)*
- `Cargo.lock` *(member-only / host-dependency sync following `SPEC-0011` R8 rules — coordinate single lockfile sync commit so CI `--locked` stays green)*

### Protected / Read-Only Paths
- `/AGENTS.md`, `/CLAUDE.md`, `crates/*/AGENTS.md`, `apps/*/AGENTS.md` *(authoring `crates/sentinel-host/AGENTS.md` and updating `/AGENTS.md` §2 are Architect/Human pre-flight governance edits, §4.8 item 1)*
- `Cargo.toml` (root) outside the single `[workspace].members` line; `deny.toml`, `rust-toolchain.toml`, `.github/**`
- `crates/sentinel-core/Cargo.toml` and every file under `crates/sentinel-core/**` EXCEPT `crates/sentinel-core/src/shp1.rs` and the single `pub mod shp1;` hunk in `crates/sentinel-core/src/lib.rs`
- `crates/sentinel-storage/**`, `crates/sentinel-providers/**`, `crates/sentinel-squant/**`, `crates/sentinel-llm/**`, `crates/sentinel-mcp/**`, `crates/sentinel-extract/**`
- `apps/desktop/**` *(the thin desktop supervisor, `HostDataHubBridge`, `IdentityResolutionPort` client + `attach_identity_port` call, and sidecar bundling belong to the `SPEC-0006` desktop host-bridge follow-up (A4 or a dedicated Spec; NOT A2, and NOT A3, which is `SPEC-0025` CS-4), §4.8 item 4)*
- `python/**`, `tools/**` EXCEPT `tools/check_deps.py`
- `docs/architecture/**`, `docs/ledger.json`, `docs/progress.json`, `docs/history.jsonl`, `docs/progress.html`
- `specs/**`, `.sentinel/**`

> **Worktree, Branch & PR Hygiene:**
> - Create the worktree on `feat/spec-0026-composition-host-runtime` from an up-to-date `main` that satisfies the Pre-Flight Gate below.
> - Push the branch and open a **draft PR** immediately before the first substantive commit lands; commit and push often so CI runs on the PR.
> - Do **NOT** commit `docs/progress.*`.
> - **`Cargo.lock` policy (following `SPEC-0011` R8):** keep the `Cargo.lock` diff strictly limited to entries caused by adding `"crates/sentinel-host"` and `crates/sentinel-host/Cargo.toml` (never re-version unrelated workspace dependencies). If running in parallel with another Rust Spec, coordinate lockfile reconciliation at merge; when CI runs `--locked`, land the clean lockfile-sync commit on the PR before review.
> - Never run repo-wide formatters.
>
> **Pre-Flight Gate (hard stop if unsatisfied):**
> Before writing code, the implementer MUST verify on `main` that:
> 1. Human ADR / Approved Spec sign-off updated `/AGENTS.md` §2 to authorize `crates/sentinel-host/`, and the Architect authored `crates/sentinel-host/AGENTS.md`.
> 2. `SPEC-0011` (9-member workspace, `sentinel-squant` rename, `tools/check_deps.py` 9-row S1 gate with `HTTP_SERVERS` & `WS_CLIENTS`, core `MarketTickPayload` / `DataHubSink` / `MarketTickEnvelope::validate()`), `SPEC-0006` (commit `a624fab`, Amendments A1+A2: `DataHubBroker`, `BrokerPublisher`), and `SPEC-0012` (`LlmGateway` + A1 `"llm_*"` vault-key naming reconciliation) are merged.
> 3. Storage Amendments `SA-1` (`AnalyticalReader`), `SA-7` (`OhlcvProvenance`), and `SA-9` (`ParquetWriter`) are merged (`SA-10` is soft with JSONL fallback).
>
> If any hard pre-flight item is missing, stop and report `BLOCKED: pre-flight` instead of editing protected paths.
>
> **Only exception: Amendment A1.1 (the pre-wire slice).** The items A1.1 lists (part of `crates/sentinel-core/src/shp1.rs` and the `pub mod shp1;` line) may be implemented before this gate is satisfied. Everything else in this Spec stays blocked by the gate.

---

## 3. Out of Scope

- **Any UI, Tauri command, or WebView code** (`apps/desktop/**`, `KEYS` passphrase modal, `NASK` right-rail, `MATRIX` grid, host status banner). The thin `apps/desktop/src-tauri/src/host/` supervisor, `HostDataHubBridge`, `IdentityResolutionPort` client (`attach_identity_port`), and sidecar bundling are tracked under Cross-Spec Need §4.8 item 4: the `SPEC-0006` desktop host-bridge follow-up (A4 or a dedicated Spec; NOT A2, and NOT A3, which is `SPEC-0025` CS-4). Merge order: `SPEC-0006` A3 (`SPEC-0025` CS-4) → `SPEC-0025` desktop hunks (`attach_identity_port` exists) → the `SPEC-0006` desktop host-bridge follow-up (calls `attach_identity_port` exactly once).
- **Windows standalone daemon mode (`--mode daemon` on Windows) in v1.** Safe Rust `std` exposes no Windows ACL API to enforce owner-only permissions on `--auth-token-file`; `--mode daemon` is **Unix-only in v1** and rejected cleanly on Windows with exit code `2` and a typed config error. Windows uses `--mode supervised` exclusively in v1.
- **Re-implementing `DataHubBroker`, tick coalescing, or freshness watchdogs.** `SPEC-0006` owns the single `DataHubBroker` and its bounded ring buffers. `sentinel-host` NEVER duplicates the broker or invents a second injection path; it drives producers through `sentinel_core::DataHubPublisher` and forwards envelopes into `BrokerPublisher::publish`.
- **Re-implementing provider connectors, HTTP gateways, rate limiters, or LLM adapters.** Those live exclusively in `crates/sentinel-providers` (`SPEC-0004`/`0007`/`0010`/`0025`) and `crates/sentinel-llm` (`SPEC-0012`).
- **Exposing any TCP, HTTP, or WebSocket listener** (`127.0.0.1:<port>` or `0.0.0.0:<port>`). Local IPC uses OS-native Named Pipes (Windows) and Unix Domain Sockets (Linux/macOS) exclusively — eliminating DNS-rebinding/`Origin` surfaces and keeping HTTP server crates (`axum`, `hyper`, `warp`, `actix-web`, `tiny_http`, `poem`, `salvo`) completely out of the dependency graph.
- **Implementing the Rosetta Stone entity-resolution HTTP connectors** (OpenFIGI, GLEIF, OpenData.org, OpenSanctions). Those belong to `SPEC-0025` (Open Risk R1). `SPEC-0026` orchestrates `SPEC-0025`'s `RosettaService` (all 7 `CS-5` obligations in §4.4.2) and ships `CanonicalPassthroughResolver` strictly as the compile-time fallback when `SPEC-0025` is not yet linked.
- **Hosting `sentinel-mcp` or running SQuant Python workers inside `sentinel-host`.** `sentinel-mcp` (`SPEC-0014`) remains a standalone stdio binary reading immutable Parquet; `sentinel-squant` (`SPEC-0009`/`SPEC-0015`) continues to be supervised by `apps/desktop/src-tauri/src/squant/` and calls `sentinel-host` over `SHP1` strictly for `llm.*` ops (`SPEC-0018`).
- **Executing `unsafe` code.** Root `Cargo.toml` sets `unsafe_code = "deny"`; every OS IPC, ACL, UID check, RSS query, and parent-liveness mechanism in this Spec uses 100% safe Rust.
- **Promoting any of the 82 command statuses in `crates/sentinel-core/src/registry.rs`.** This Spec is runtime infrastructure; commands remain at their current status.

---

## 4. Contracts & Types

`sentinel-host` and `sentinel_core::shp1` MUST obey **S1** (§4.1), **S2** (zero `.unwrap()`, `.expect()`, or locks across `.await`; every blocking storage/FS call via `spawn_blocking`), **S3/D4** (zero >1,000-row tabular JSON over IPC; `OrderBookSnapshot` capped at ≤500 levels per side / ≤1,000 total rows per `SHP1` frame; bulk historical batches persist to Parquet and are read via Arrow IPC), **S4/D2** (single `DataHubBroker` flow via `BrokerPublisher`), **S5** (zero `println!`/`dbg!`, zero plaintext keys in logs, errors, CLI argv, env vars, or outbound IPC payloads; write-only inbound exception for `vault.unlock`/`vault.put_secret` over zeroized binary payloads; all key material `Zeroizing`), **S6** (permissive licenses passing unchanged `deny.toml`; `jiff` 1.x only; `chrono` banned as a **direct** dependency only, transitively permitted solely via `arrow-*`/`parquet`), **D1** (canonical IDs before storage or publish), **D3** (mandatory `as_of` / raw OHLCV separation), and **D5** (explicit freshness badges & provenance). Public async traits use `fn ... -> impl Future<Output = ...> + Send`, never `async fn`.

### 4.1 Rule S1 & S5 Preservation — Architecture, Root `Cargo.toml` & `tools/check_deps.py`

Sentinel's operational constitution enforces two mutually constraining isolation boundaries that cannot both be satisfied inside `apps/desktop/src-tauri`:

1. **Rule S1 (Unidirectional Layer Hierarchy):** `sentinel-desktop` and `sentinel-squant` may NEVER link `sentinel-providers`, `sentinel-llm`, `sentinel-extract`, `sentinel-mcp`, `sentinel-host`, or any HTTP/WebSocket client (`reqwest`, `hyper`, `ureq`, `tokio-tungstenite`). Simultaneously, `sentinel-providers` and `sentinel-llm` may NEVER link `sentinel-storage` or database drivers (`duckdb`, `rusqlite`).
2. **Rule S5 (Zero Secret Exposure):** Decrypted BYOK keys from `sentinel_storage::Vault` must NEVER enter WebView JS/TS memory, `sentinel-squant` Python worker environments, `sentinel-mcp` (`SPEC-0014` §4.1), logs, or **outbound** IPC messages. The sole write-only **inbound** exception is `vault.unlock` / `vault.put_secret` carrying user-entered passphrases or API keys from `ClientRole::Desktop` / `Admin` into `sentinel-host` over a binary zeroizable frame (`SHP1_FLAG_BINARY_SECRET`, §4.3.3).

Placing a dedicated out-of-process composition root at **`crates/sentinel-host`** — paired with the std-only wire codec **`sentinel_core::shp1`** — resolves both constraints without weakening any S1/S5 gate:

```mermaid
flowchart LR
    subgraph Desktop["apps/desktop (sentinel-desktop) — NO HTTP, NO Outbound Vault Keys"]
        UI["WebView UI + Command Bar + Perspective"]
        Broker["DataHubBroker (SPEC-0006 a624fab) — BrokerPublisher seam"]
        IdChain["IdentityState + attach_identity_port (SPEC-0025)"]
        SQuant["sentinel-squant Host + WorkerPool (GatewayIpcClient, SPEC-0018)"]
        Bridge["HostDataHubBridge + Supervisor (SPEC-0006 host-bridge follow-up)"]
        UI <-->|"tauri-specta + SNF1 Arrow"| Broker
        UI <-->|"resolve_identity"| IdChain
        UI <-->|"squant_control / arrow"| SQuant
        Bridge -->|"BrokerPublisher::publish()"| Broker
        Bridge -->|"IdentityResolutionPort"| IdChain
        Broker -.->|"0->1 / 1->0 topic demand"| Bridge
    end

    subgraph Host["crates/sentinel-host (sentinel-host) — Composition Root"]
        IPC["SHP1 Local IPC Server (Named Pipe / Unix Socket 0600 + 256-bit Mutual HMAC Auth)"]
        Vault["VaultHost (Sole Unlocked Vault — AES-256-GCM + Zeroizing)"]
        Ingest["HostIngestPublisher (impl DataHubPublisher / DataHubSink + Boot-Epoch Sequence)"]
        Prov["ProviderOrchestrator (sentinel-providers: Wave 2/3/4)"]
        Rosetta["RosettaService (SPEC-0025) / Passthrough Fallback"]
        LLM["LlmGateway (SPEC-0012 — VaultCredentialSource + HostUsageSink)"]
        Vault -.->|"per-call Zeroizing key"| Prov
        Vault -.->|"per-call Zeroizing key"| Rosetta
        Vault -.->|"per-call Zeroizing key"| LLM
        Rosetta <-->|"index() / resolve_vendor_batch"| Prov
        Prov --> Ingest
        Ingest -->|"SHP1 DataHubEnvelope"| IPC
        Rosetta <-->|"SHP1 identity.resolve"| IPC
        LLM <-->|"SHP1 llm.*"| IPC
    end

    subgraph Disk["Local Storage (<data_root>)"]
        Parquet["Immutable Parquet Partitions (OHLCV, Macro PIT, Corp Actions, stream_*)"]
        SQLite["state.sqlite3 (WAL — byok_vault, rosetta_*, ingestion_jobs, llm_audit)"]
    end

    Bridge <==>|"SHP1 (ClientRole::Desktop: DataHub + Heartbeat/HostEvent + Vault + Identity + LLM)"| IPC
    SQuant <==>|"SHP1 (ClientRole::Squant: llm.* + health.ping only)"| IPC
    Prov -->|"ParquetWriter (SA-9, no DuckDB) + Recorder"| Parquet
    Vault <--> SQLite
    Rosetta <-->|"Single RW Writer"| SQLite
    LLM -->|"HostUsageSink"| SQLite
    Broker -->|"AnalyticalReader (SA-1, lock-free)"| Parquet
```

**S1 Dependency Position of `sentinel-host`:**

| Crate | Allowed Internal Deps | Forbidden (Direct + Transitive) | Forbidden (Direct Only) |
|---|---|---|---|
| `sentinel-host` | `sentinel-core`, `sentinel-storage`, `sentinel-providers`, `sentinel-llm` *(optional Wave 6+: `sentinel-extract`)* | `sentinel-desktop`, `sentinel-squant`, `sentinel-mcp`, UI crates (`tauri`, `tauri-build`, `tauri-specta`, `wry`, `tao`), HTTP servers (`axum`, `actix-web`, `warp`, `tiny_http`, `poem`, `salvo`) | HTTP clients (`reqwest`, `hyper`, `ureq`, `tokio-tungstenite`), DB drivers (`duckdb`, `rusqlite`), `chrono` *(transitively permitted ONLY via `arrow-*` / `parquet`)* |

- **Leaf-root invariant:** **Zero** other workspace crates may depend on `sentinel-host`. `sentinel-desktop` and `sentinel-squant` communicate with `sentinel-host` strictly over the frozen `SHP1` wire contract shared in `sentinel_core::shp1` (§4.3.3), never by linking `sentinel-host`.
- **Single TLS stack:** Outbound HTTPS/WSS remains solely inside `sentinel-providers` and `sentinel-llm`, both pinned to `reqwest 0.12` + `rustls` (`ring` provider) + native roots (`no aws-lc-rs`, `no webpki-roots`).
- **Root `Cargo.toml` edit (owned by `SPEC-0026`):**
  - Add `"crates/sentinel-host"` to `[workspace].members`.
  - Keep `sentinel-host` strictly **OUT** of `[workspace.dependencies]` (no workspace crate may ever depend on it).
- **`tools/check_deps.py` edit (owned by `SPEC-0026`, landing atomically with root `Cargo.toml`):**
  - Add `"sentinel-host"` to `WORKSPACE_CRATES` (bringing the workspace from 9 to **10** members).
  - Update the module docstring table to 10 rows.
  - Reuse `SPEC-0011`'s existing `HTTP_SERVERS` constant and add the exact `RULES` row:
    ```python
    "sentinel-host": Rule(
        frozenset({"sentinel-core", "sentinel-storage", "sentinel-providers", "sentinel-llm"}),
        UI_CRATES | HTTP_SERVERS,
    ),
    ```
    *(Direct declarations of `HTTP_CLIENTS`, `WS_CLIENTS`, `DB_DRIVERS`, and `chrono` in `crates/sentinel-host/Cargo.toml` are enforced by `HOST_CARGO_TOML_CLEAN_OK` and `HOST_TREE_CLEAN_OK` in §6.)*
  - Add `"sentinel-host": ["sentinel-core", "sentinel-storage", "sentinel-providers", "sentinel-llm"]` to the `clean` synthetic graph in `self_test()`, and append exactly **4 new self-test cases (cases 31–34)** proving:
    - Case 31: `sentinel-desktop -> sentinel-host` is rejected;
    - Case 32: `sentinel-squant -> sentinel-host` is rejected;
    - Case 33: `sentinel-host -> tauri` is rejected;
    - Case 34: `sentinel-host -> axum` is rejected.
  - Update the expected output counts to `CHECK_DEPS_SELF_TEST_OK 34 cases` and `CHECK_DEPS_OK 10 workspace members satisfy Rule S1 (direct + transitive)`.

### 4.2 Workspace Placement, Process Model & CLI (`src/main.rs`, `src/config.rs`)

- **Placement:** `crates/sentinel-host/` (mirrors `crates/sentinel-mcp/` as a workspace binary + library crate: `[[bin]] name = "sentinel-host", path = "src/main.rs"`, `[lib] name = "sentinel_host", path = "src/lib.rs"`). Creating this top-level crate directory requires Architect + Human ADR approval of `/AGENTS.md` §2 (Pre-Flight Gate item 1).
- **CLI (hand-parsed from `std::env::args_os`, no CLI parser crate):**
  ```text
  sentinel-host serve
    --data-root <DIR>
    [--mode supervised|daemon]             (default: supervised; daemon is Unix-only in v1)
    [--ipc-endpoint <NAME_OR_PATH>]        (REQUIRED in supervised mode; optional in Unix daemon mode)
    [--auth-token-stdin | --auth-token-file <PATH>]
    [--config <TOML_PATH>]                 (default: <data_root>/host/host.toml)
    [--log-level error|warn|info|debug]    (default: info)
  sentinel-host --version
  ```
  - `--data-root` is mandatory. **`SENTINEL_DATA_ROOT`** (fallback for `--data-root`) and, on Linux, **`$XDG_RUNTIME_DIR`** (default runtime socket parent dir in Unix daemon mode) are the **sole environment variables consulted**; all other env vars are ignored and never logged.
  - **No `--duckdb-memory-mb` flag:** `sentinel-host` NEVER opens DuckDB (partition writes go exclusively through pure Arrow→Parquet `ParquetWriter`, §4.4.3).
  - **Platform mode enforcement:** `--mode daemon` is **Unix-only in v1**. On Windows, `--mode daemon` exits immediately with code `2` and typed `HostError::UnsupportedMode("daemon mode is Unix-only in v1; use --mode supervised on Windows")`.
  - **Explicit endpoint in `supervised` mode:** in `--mode supervised`, `--ipc-endpoint <NAME_OR_PATH>` is **mandatory** (supplied explicitly by the desktop supervisor; exit `2` if omitted). The desktop supervisor NEVER parses stderr logs for endpoint discovery.
  - **Token delivery:** exactly one token source is mandatory in `serve`: `--auth-token-stdin` (required in `supervised` mode) or `--auth-token-file <PATH>` (allowed in Unix `daemon` mode only). Passing a secret on the command line or via an environment variable is **forbidden** (visible in `ps`/Task Manager; Rule S5).
  - **Diagnostics:** go strictly to **stderr** via `tracing-subscriber` with a mandatory redaction filter; `stdout` is unused except for `sentinel-host --version` (single `std::io::Write` call, keeping `print_stdout`/`print_stderr` = `deny`).
- **Configuration (`<data_root>/host/host.toml`, defaults embedded in `config/default_host.toml`):**
  ```rust
  /// Redacted wrapper for RFC-compliant SEC EDGAR contact string (`"<App> <Email>"`).
  /// Treated as PII: `Debug` and `Display` ALWAYS print `"[REDACTED_UA]"`.
  #[derive(Clone, serde::Deserialize)]
  #[serde(transparent)]
  pub struct RedactedContactString(String);

  #[derive(Clone, serde::Deserialize)]
  #[serde(deny_unknown_fields)]
  pub struct HostConfig {
      pub heartbeat_interval_ms: u32,        // default: 5_000 (range 1_000..=30_000)
      pub unsubscribe_linger_ms: u32,        // default: 5_000 (prevents WS churn on tab switch)
      pub shutdown_grace_ms: u32,            // default: 5_000 (range 1_000..=15_000)
      pub max_concurrent_connections: u16,   // default: 16 (range 2..=64)
      pub ingest_queue_capacity: usize,      // default: 4_096 envelopes
      pub recorder_enabled: bool,            // default: true when SPEC-0007 is linked
      pub rosetta_maintenance_interval_ms: u32, // default: 10_000 (minimum 10_000; <= 1 tick / 10 s)
      pub rosetta_maintenance_budget_jobs: u32, // default: 250 (range 1..=1_000; SPEC-0025 §4.6 cap)
      pub rosetta_sanctions_enabled: bool,   // default: false (explicit BYOK opt-in; SPEC-0025)
      pub llm_daily_budget_micro_usd: u64,   // default: 25_000_000 ($25.00/day host ceiling)
      pub llm_squant_daily_budget_micro_usd: u64, // default: 5_000_000 ($5.00/day cap for sq.ai)
      pub llm_max_requests_per_minute: u32,  // default: 60 (host-level cap across all clients)
      pub sec_edgar_user_agent: Option<RedactedContactString>, // PII-redacted; never logged
      pub routing_config_path: Option<std::path::PathBuf>, // optional override for SPEC-0012 RoutingConfig
      pub user_llm_manifests_dir: Option<std::path::PathBuf>, // optional override for local models (Ollama/vLLM)
      pub user_llm_pricing_path: Option<std::path::PathBuf>,
  }
  ```
  `HostConfig` implements `fmt::Debug` (redacting `sec_edgar_user_agent` as `"[REDACTED_UA]"`). Unknown TOML keys or out-of-range values (`rosetta_maintenance_interval_ms < 10_000` or `rosetta_maintenance_budget_jobs > 1_000`) fail startup with exit code `2`.

### 4.3 Local Authenticated IPC Protocol (`SHP1`) & Shared `sentinel_core::shp1` Codec

Host IPC module layout: `crates/sentinel-host/src/ipc/{mod.rs, transport.rs, auth.rs, server.rs}`.
Shared wire codec & DTOs: **`crates/sentinel-core/src/shp1.rs`** (re-exported via `pub mod shp1;` in `crates/sentinel-core/src/lib.rs`).

#### 4.3.1 OS-Native Transport & ACLs (Zero TCP, Zero `unsafe`)
- **Windows (`--mode supervised` only in v1):** Named Pipe `\\.\pipe\sentinel-host-<session_id_16hex>` (supplied explicitly via `--ipc-endpoint`) via `tokio::net::windows::named_pipe::ServerOptions`:
  - First listener instance MUST set `first_pipe_instance(true)` (fails closed if a rogue process already squatted the pipe name) and `reject_remote_clients(true)` on every instance.
  - Pipe mode: byte stream, full duplex, max instances = `max_concurrent_connections`.
  - Default pipe DACL allows local clients to connect; the mandatory 256-bit mutual HMAC-SHA256 handshake (§4.3.2) cryptographically blocks any unauthorized local process without `unsafe` Win32 FFI.
- **Linux / macOS (`supervised` or `daemon`):** Unix Domain Socket via `tokio::net::UnixListener`:
  - In `supervised` mode, uses the explicit `--ipc-endpoint <PATH>`. In `daemon` mode when `--ipc-endpoint` is omitted, defaults to `<runtime_dir>/sentinel-host-<session_id_16hex>.sock`, where `<runtime_dir>` is `$XDG_RUNTIME_DIR/sentinel` (Linux, when `$XDG_RUNTIME_DIR` is set and absolute) or `<data_root>/run` (macOS/fallback).
  - **Safe current-UID discovery (zero `unsafe`, no `libc::geteuid`):** create a private probe/runtime directory using `std::fs::DirBuilder::new().recursive(false).mode(0o700)` and read its owner UID via `std::os::unix::fs::MetadataExt::uid()`. Verify the parent socket directory has mode `(mode & 0o777) == 0o700` and `metadata.uid() == current_uid`; refuse to start (exit `2`) if permissions are broader or owned by another UID.
  - **macOS `sun_path` 104-byte limit guard:** before binding, verify `socket_path.as_os_str().as_encoded_bytes().len() <= 100` (leaving headroom under macOS's 104-byte `sockaddr_un.sun_path` limit including NUL). In auto-generated daemon mode, if `<runtime_dir>/sentinel-host-<16hex>.sock` exceeds 100 bytes, fall back automatically to a short owner-only `0700` directory under `std::env::temp_dir()` (e.g. `<temp_dir>/sh-<uid>/h-<16hex>.sock`), verified `0700` and owned by `current_uid`; if an explicit `--ipc-endpoint` exceeds 100 bytes, fail startup with exit code `2` and `HostError::SocketPathTooLong`.
  - Socket file permissions immediately restricted to `0600` (`std::fs::set_permissions`); any stale socket file is unlinked only after verifying a non-blocking connect returns `ConnectionRefused`.
  - Every accepted `UnixStream` checks `stream.peer_cred()?.uid() == current_uid` (100% safe `tokio` API); mismatches are closed immediately and logged.
- **Zero TCP/HTTP:** Neither `crates/sentinel-host/src/**` nor `crates/sentinel-core/src/shp1.rs` may EVER use `TcpListener`, `TcpStream`, or any HTTP server crate (enforced by §6 source-scan check).

#### 4.3.2 Mutual Session Token Handshake (Anti-Hijacking)
- **Token delivery:**
  - `supervised` mode (`--auth-token-stdin`): supervisor generates 32 random bytes (`getrandom`), writes 64 lowercase hex chars + `\n` to child `stdin`, and holds `stdin` open as the liveness pipe. Host reads the line into `Zeroizing<String>`, decodes into `Zeroizing<[u8; 32]>`, and wipes the line buffer immediately.
  - Unix `daemon` mode (`--auth-token-file <PATH>`): host verifies via `std::os::unix::fs::MetadataExt` that the file is regular, owned by `current_uid`, and has mode `(mode & 0o077) == 0` (owner-only `0600`/`0400`) before reading 64 hex chars into `Zeroizing<[u8; 32]>`, refusing to start (exit `2`) if overly permissive, a symlink, or malformed.
  - **Per-role derived sub-keys (library-level least privilege):** Using HMAC-SHA256 from the root `session_token`, the host derives role-scoped keys:
    - `K_desktop = HMAC-SHA256(session_token, b"sentinel-host-v1:role:desktop")`
    - `K_squant  = HMAC-SHA256(session_token, b"sentinel-host-v1:role:squant")`
    - `K_admin   = HMAC-SHA256(session_token, b"sentinel-host-v1:role:admin")` (enabled in Unix `daemon` mode only)
    The desktop supervisor passes **only** `K_squant` (never `session_token` or `K_desktop`) to `SquantHostConfig` for `SPEC-0018`'s `GatewayIpcClient`. Because `sentinel-squant` runs inside the `apps/desktop` process (which holds `session_token`), this provides a **library/component-level least-privilege boundary** preventing `sentinel-squant` / `sq.ai` bugs or misuse from invoking vault, DataHub, or shutdown ops (not an OS process boundary against a compromised desktop process); Python worker processes still receive **neither** `K_squant` nor the IPC endpoint (`SPEC-0009` §4.7).
- **4-message mutual challenge-response (5 s hard handshake timeout):**
  1. **Client → Host (`Hello`):** `{ protocol_version: 1, client_role: "desktop" | "squant" | "admin", client_nonce_hex: <64 hex> }`
  2. **Host → Client (`Challenge`):** `{ host_pid: u32, host_nonce_hex: <64 hex>, host_mac_hex: HMAC-SHA256(K_role, b"sentinel-host-v1:server:" || client_nonce || host_nonce) }`
     - Client verifies `host_mac_hex` in constant time (`subtle::ConstantTimeEq`). Failure aborts immediately, defeating pipe/socket squatting.
  3. **Client → Host (`Auth`):** `{ client_mac_hex: HMAC-SHA256(K_role, b"sentinel-host-v1:client:" || role_str || host_nonce || client_nonce) }`
     - Host verifies `client_mac_hex` in constant time. Failure immediately closes the connection and records a redacted auth-failure warning (never logs keys or MACs).
  4. **Host → Client (`Ready`):** `{ host_version: String, protocol_version: 1, capabilities: Vec<String>, vault_unlocked: bool, active_providers: Vec<String> }`.

#### 4.3.3 Frozen Binary Frame Layout (`SHP1`) & Shared `crates/sentinel-core/src/shp1.rs`

To avoid triplicating the wire codec and non-serde payload mirror DTOs across `sentinel-host`, `apps/desktop`, and `sentinel-squant`, the frozen `SHP1` codec and DTOs live in **`crates/sentinel-core/src/shp1.rs`** (pure `std` + `sentinel-core`'s existing `serde` dependency — **zero** new dependencies in `crates/sentinel-core/Cargo.toml`!).

Every message on the local pipe/socket uses a 20-byte fixed little-endian header (`Shp1Header::HEADER_LEN = 20`):

```text
offset  0 : [u8; 4]  magic        = b"SHP1"
offset  4 : u8       version      = 1
offset  5 : u8       frame_kind   (1 = ControlReq, 2 = ControlResp, 3 = DataHubEnvelope,
                                   4 = LlmStreamEvent, 5 = Heartbeat, 6 = Error,
                                   7 = HostEvent)
offset  6 : u16 LE   flags        (bit 0 = SHP1_FLAG_BINARY_SECRET [0x0001], allowed ONLY
                                   on ControlReq for vault.unlock / vault.put_secret;
                                   all other bits MUST be 0; MUST be 0 on all other kinds)
offset  8 : u64 LE   request_id   (non-zero for request/response/stream; 0 for unsolicited pushes)
offset 16 : u32 LE   payload_len  (0..=4_194_304; hard 4 MiB ceiling;
                                   <= 262_144 for DataHubEnvelope; <= 65_536 for BINARY_SECRET)
offset 20 : [u8; payload_len]     UTF-8 JSON payload (flags == 0) OR binary zeroizable secret
                                   payload (flags == SHP1_FLAG_BINARY_SECRET)
```

**Frozen Contracts inside `crates/sentinel-core/src/shp1.rs`:**
1. **Header codec & fail-closed bounds:**
   - `Shp1Header::encode(&self) -> [u8; 20]` and `Shp1Header::decode(bytes: &[u8; 20]) -> Result<Self, CoreError>`.
   - Invalid `magic`, `version != 1`, unknown `frame_kind`, invalid `flags` (any bit other than `0x0001`, or `0x0001` on any frame kind other than `ControlReq`), or `payload_len` exceeding the per-kind ceiling immediately terminates the connection and increments `ipc_protocol_errors`.
2. **Binary zeroizable secret framing (`SHP1_FLAG_BINARY_SECRET = 0x0001` — Rule S5 write-only inbound exception):**
   - Secret-bearing `vault.unlock` and `vault.put_secret` frames NEVER pass through `serde_json` or `sonic-rs` (which allocate non-zeroized `String` copies).
   - Instead, `sentinel-host` reads the frame payload directly into a `Zeroizing<Vec<u8>>` buffer and decodes it via `shp1::decode_binary_secret_req(&[u8])` (returning borrowed `&[u8]` slices into the caller's `Zeroizing<Vec<u8>>` buffer):
     - `sub_op: u8` (`1 = vault.unlock.passphrase`, `2 = vault.unlock.key_material`, `3 = vault.put_secret`);
     - followed by `u16 LE` length-prefixed UTF-8/byte fields (`[passphrase]`, `[key_material_32b]`, or `[provider_id, key_name, secret_bytes]`).
   - The host copies secret bytes directly into `sentinel_storage::SecretString` / `SecretBytes` (`Zeroizing`), and wipes the `Zeroizing<Vec<u8>>` frame buffer immediately on drop.
   - Sending `vault.unlock` or `vault.put_secret` as plain JSON (`flags == 0`) is rejected with `PROTOCOL_ERROR`.
3. **Mirror `DataHubEnvelopeDto` & Rule S3 `BookSnapshot` Cap:**
   - Because `SPEC-0011` §4.4 keeps `MarketTickPayload` non-serde, `sentinel_core::shp1` defines `DataHubEnvelopeDto` + `MarketTickPayloadDto` (`Quote`, `BookDelta`, `BookSnapshot`, `Trade`, `PerpStats`, `Status`) and lossless `TryFrom` conversions to/from `crate::datahub::MarketTickEnvelope`.
   - `sequence` travels as a decimal `String` (or `u64` in Rust `shp1` structs — JSON decimal `String` when needed for JS safety); `received_at_ns` travels as `i64`.
   - **Rule S3 cap:** `SHP1_MAX_BOOK_SNAPSHOT_LEVELS_PER_SIDE = 500` (**≤ 1,000 total rows** per `SHP1` frame). `DataHubEnvelopeDto::try_from` / validator rejects any `BookSnapshot` with `bids.len() + asks.len() > 1_000`; producers with deeper books MUST either truncate to top-500 per side (setting `truncated: true`) or persist/ship the full book via Apache Arrow IPC.
   - `DataHubEnvelopeDto` NEVER carries `DataHubTopic::ProviderHealth`, `MacroPit`, or `NewsStream` (`MarketTickEnvelope::validate()` rejects them).
4. **Control Push Frames (`FrameKind::Heartbeat` & `FrameKind::HostEvent` — replaces DataHub `ProviderHealth`):**
   - `HeartbeatPayload` (`FrameKind::Heartbeat`, `request_id = 0`, sent every `heartbeat_interval_ms`):
     ```rust
     #[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
     pub struct HeartbeatPayload {
         pub uptime_ms: u64,
         pub rss_mb: f64,
         pub vault_unlocked: bool,
         pub active_subscriptions: u32,
         pub active_llm_streams: u32,
         pub provider_states: std::collections::BTreeMap<String, ProviderHealthState>,
         pub sent_at: String, // RFC 3339 UTC
     }
     ```
   - `ProviderHealthState`: `Healthy | Degraded | MissingCredential | VaultLocked | RateLimited | Offline`.
   - `HostEvent` (`FrameKind::HostEvent`, `request_id = 0`, unsolicited host→desktop push on state transitions or batch completion):
     ```rust
     #[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
     #[serde(tag = "event", rename_all = "snake_case")]
     pub enum HostEvent {
         ProviderHealthChanged {
             provider_id: String,
             state: ProviderHealthState,
             detail: Option<String>, // strictly redacted; never secrets or user text
             observed_at: String,    // RFC 3339 UTC
         },
         DataReady {
             job_id: String,
             provider_id: String,
             dataset: String,             // e.g. "ohlcv_raw", "macro_pit", "corporate_actions", "filings"
             partition_paths: Vec<String>,// relative to parquet_root
             row_count: u64,
             completed_at: String,        // RFC 3339 UTC
         },
         VaultStateChanged {
             unlocked: bool,
             observed_at: String,
         },
         RosettaDeltaAvailable {
             generation: u64,
             observed_at: String,
         },
     }
     ```
5. **Control, Vault Metadata, Identity & LLM DTOs:**
   - `VaultMetadataDto { pub provider_id: String, pub key_name: String, pub updated_at: String }` — explicit 1:1 mapping from `sentinel_storage::SecretMetadata { provider_id, key_name, updated_at: Timestamp }` (RFC 3339 UTC string; NEVER plaintext secret values).
   - `IdentityLookupDto` / `IdentityResolutionDto` — lossless mirror of `SPEC-0025` §4.1.5 `IdentityLookup` and `IdentityResolution` (`Resolved`, `Ambiguous { candidates }`, `NotFound`, `Unavailable { reason }`), so `sentinel-host` and `apps/desktop`'s `IdentityResolutionPort` client share one exact wire schema.
   - `HelloMsg`, `ChallengeMsg`, `AuthMsg`, `ReadyMsg`, `ControlRequest`, `ControlResponse`, `ErrorPayload`, `LlmStreamEventDto`.
6. **Golden Byte Fixtures:** Unit tests in `crates/sentinel-core/src/shp1.rs` lock exact 20-byte header encodings (for all 7 `FrameKind`s and `SHP1_FLAG_BINARY_SECRET`) and binary-secret frame round-trips; integration tests in `crates/sentinel-host/tests/fixtures/shp1/` validate full JSON/frame fixtures against the exact same `sentinel_core::shp1` codec.

#### 4.3.4 Role-Based Operation Matrix (`ClientRole` RBAC)

| Operation (`op`) | Allowed Roles | Frame / Description & Bounds |
|---|---|---|
| `health.ping` | `Desktop`, `Squant`, `Admin` | `ControlReq` (JSON) → returns `HeartbeatPayload` snapshot (uptime, RSS, vault state, provider health map) |
| `datahub.subscribe` | `Desktop`, `Admin` | `ControlReq` (JSON) → registers demand for canonical `DataHubTopic` string (validated via `DataHubTopic::from_str`; ≤ 256 bytes) |
| `datahub.unsubscribe` | `Desktop`, `Admin` | `ControlReq` (JSON) → decrements demand; starts `unsubscribe_linger_ms` timer before deactivating connector |
| `datahub.request_snapshot` | `Desktop`, `Admin` | `ControlReq` (JSON) `{ topic }` → asks the connector that owns a book topic (`MarketBook`, `PredictionBook` or `PerpBook`; validated via `DataHubTopic::from_str`; ≤ 256 bytes; any other family returns an error and reaches no connector) for a `BookSnapshot` from its local book (A1). Fire-and-forget: the `ControlResp` acknowledges receipt and never waits for the snapshot. A topic with no active demand is ignored and counted. Rate-limited per topic to one forwarded request per **1 s** (the `SPEC-0006` A6 window), measured from the last request forwarded for that topic; a request inside the window is never dropped: it marks the topic pending, and all requests marked inside one window are forwarded as **one** request when the window ends, without another call |
| `provider.trigger_sync` | `Desktop`, `Admin` | `ControlReq` (JSON) → requests bounded batch TET sync (e.g. `macro:pit:*`, OHLCV backfill, filings) persisting to Parquet and pushing `HostEvent::DataReady` |
| `provider.list_status` | `Desktop`, `Admin` | `ControlReq` (JSON) → lists registered `ProviderManifest` summaries + `ProviderHealthState` (zero secrets) |
| `identity.resolve` | `Desktop`, `Admin` | `ControlReq` (JSON) → carries `IdentityLookupDto` → `IdentityResolutionDto` (`SPEC-0025` `IdentityLookup` → `IdentityResolution`, read-only over IPC, D1) |
| `vault.unlock` | `Desktop`, `Admin` | `ControlReq` (**`SHP1_FLAG_BINARY_SECRET` ONLY**, Rule S5 write-only inbound exception) → unlocks `Vault` with passphrase or 32-byte key material (zeroized immediately after KDF); pushes `HostEvent::VaultStateChanged` |
| `vault.lock` | `Desktop`, `Admin` | `ControlReq` (JSON) → clears unlocked `Vault`, drains in-flight borrows so master key zeroizes deterministically, cancels BYOK-dependent streams, pushes `HostEvent::VaultStateChanged` |
| `vault.put_secret` | `Desktop`, `Admin` | `ControlReq` (**`SHP1_FLAG_BINARY_SECRET` ONLY**, Rule S5 write-only inbound exception) → stores encrypted BYOK secret in `Vault`; binary frame buffer zeroized on drop |
| `vault.delete_secret` | `Desktop`, `Admin` | `ControlReq` (JSON) → deletes BYOK secret from `Vault` |
| `vault.list_metadata` | `Desktop`, `Admin` | `ControlReq` (JSON) → returns `Vec<VaultMetadataDto>` (`provider_id`, `key_name`, `updated_at` mapped from `SecretMetadata.updated_at` — NEVER plaintext values) |
| `llm.list_profiles` | `Desktop`, `Squant`, `Admin` | `ControlReq` (JSON) → returns `Vec<LlmProfileInfo>` (id, display name, provider kind, locality, capabilities, pricing `as_of`) |
| `llm.plan` | `Desktop`, `Squant`, `Admin` | `ControlReq` (JSON) → dry-run `LlmGateway::plan` → `RoutePlan` + worst-case `CostEstimate` (for egress-consent UI) |
| `llm.stream` | `Desktop`, `Squant`, `Admin` | `ControlReq` (JSON) → starts streaming completion → `FrameKind::LlmStreamEvent` sequence (`Started`, `TextDelta`, `ToolCallDelta`, `Usage`, `Finished`, `Error`) |
| `llm.complete_structured` | `Desktop`, `Squant`, `Admin` | `ControlReq` (JSON) → runs `LlmGateway::complete_structured` with JSON Schema validation + bounded repair |
| `llm.cancel` | `Desktop`, `Squant`, `Admin` | `ControlReq` (JSON) → aborts in-flight LLM `request_id` (caller may cancel only its own connection's requests) |
| `llm.update_config` | `Desktop`, `Admin` | `ControlReq` (JSON) → validates new `RoutingConfig` (egress mode `Standard`/`LocalOnly`/`Offline`, routing chains) and atomically rebuilds `Arc<LlmGateway>` |
| `host.shutdown` | `Desktop`, `Admin` | `ControlReq` (JSON) → initiates graceful bounded shutdown sequence (§4.6) |

Any call outside the caller's allowed role returns `FrameKind::Error { code: "FORBIDDEN_ROLE", ... }` without invoking the handler.

`datahub.request_snapshot` (A1) adds an op to the op set in `sentinel_core::shp1` (owned by this Spec); frame kinds, the header and `DataHubEnvelope` are unchanged. The orchestrator routes each forwarded request to the connector that owns the topic: a `SPEC-0007` connector answers through its snapshot-now handle (`SPEC-0007` §4.1, A5: the host calls `SnapshotRequests::request_topic` on the handle it took with `Supervisor::snapshot_requests()` before `run_until`) with a local-book snapshot at its next housekeeping tick, at least 1 s after that book's last snapshot. It is never a venue REST resync, so no request goes through the `SPEC-0028` gateway, breaker or admission. A request on an unsynced book is dropped, because the resync snapshot answers it, and a topic that is not a book of that supervisor returns `false` and is counted in `SupervisorStats::snapshot_requests_ignored`. A producer without a local book (a polling adapter) ignores the request and counts it.

---

### 4.4 Exact Alignment with `SPEC-0006` Producer Injection Seam (`src/ingest/`)

> **Architectural Invariant (NO Second Injection Path):** Amended `SPEC-0006` (commit **`a624fab`**, Amendments **A1+A2** & §4.1) froze the desktop's single producer seam: `DataHubBroker` implements `sentinel_core::DataHubPublisher` + `DataHubSubscriber` and exposes `DataHubBroker::publisher(&self) -> BrokerPublisher`, a cheap `Clone + Send + Sync + 'static` handle implementing `DataHubPublisher` (and `DataHubSink` via `SPEC-0011`). `SPEC-0026` **strictly aligns** with that exact seam and creates **zero** alternate broker, ring buffer, or WebView push path.

Module layout: `src/ingest/{mod.rs, publisher.rs, orchestrator.rs, demand.rs, storage_writer.rs, resolver.rs}`.

#### 4.4.1 `HostIngestPublisher` ↔ `BrokerPublisher` End-to-End Seam & Cross-Restart Sequence Monotonicity
```rust
/// Concrete producer sink injected into every `sentinel-providers` connector inside `sentinel-host`.
/// Implements `sentinel_core::DataHubPublisher` and `sentinel_core::DataHubSink` (SPEC-0011).
#[derive(Clone)]
pub struct HostIngestPublisher {
    /* per-(provider, topic) upstream validator + boot-epoch monotonic sequence re-stamper
       + keyed per-topic latest slot (quotes) + bounded per-topic queues (books/trades) */
}

impl sentinel_core::DataHubPublisher for HostIngestPublisher {
    fn publish(
        &self,
        envelope: sentinel_core::MarketTickEnvelope,
    ) -> impl std::future::Future<Output = Result<(), sentinel_core::CoreError>> + Send;
}
```

1. **Producer-side validation (`SPEC-0011` §4.4.3):**
   - Every `SPEC-0007` streaming connector (generic over `P: DataHubPublisher` or `Arc<dyn DataHubSink>`) and every polling adapter (`SPEC-0004` `Brapi`, `SPEC-0010` Tiingo IEX) receives a cloned `HostIngestPublisher`.
   - `HostIngestPublisher::publish` runs `envelope.validate()?` (`SPEC-0011` §4.4.3: verifies topic family matches payload kind and topic key equals payload instrument/FIGI — Rule **D1**). Because `validate()` rejects `MarketTickPayload` on `DataHubTopic::ProviderHealth`, `MacroPit`, and `NewsStream` with `CoreError::InvalidTopic`, `HostIngestPublisher` **NEVER** emits `ProviderHealth` envelopes; health/credential/DataReady updates travel exclusively as `SHP1` `Heartbeat` and `HostEvent` control frames (§4.3.3).
   - `HostIngestPublisher` validates that the upstream connector's raw `envelope.sequence` is strictly increasing per `(source_provider, topic)` within the current host boot (rejecting connector duplicate/out-of-order bugs with `CoreError::InvalidTopic` + counter `host_upstream_out_of_order`).
2. **Monotonic cross-restart `sequence` re-stamping (Binding Contract):**
   - `SPEC-0006` §4.2.1 strictly rejects any `envelope.sequence <= last_accepted` for `(topic, source_provider)` as `dropped_out_of_order`. When `sentinel-host` crashes and restarts, connectors restart their local counters at `1` while the desktop `DataHubBroker` retains its pre-crash high-water mark.
   - To guarantee **zero post-restart drops** without mutating `DataHubBroker`, `HostIngestPublisher` **re-stamps `envelope.sequence`** before enqueuing/transmitting over `SHP1`:
     - At boot, `sentinel-host` computes `boot_epoch_ms = max(clock_now_unix_ms, persisted_boot_epoch_ms + 1)` and persists `boot_epoch_ms` atomically to `<data_root>/host/boot_epoch` (temp file + rename, surviving both sub-millisecond restarts in tests and backward NTP clock adjustments).
     - `boot_base: u64 = boot_epoch_ms.checked_shl(20)` (giving >1,000,000 ticks/ms of headroom per `(source_provider, topic)` and no overflow until well past year 2500).
     - Each `(source_provider, topic)` holds a monotonic `AtomicU64` initialized to `boot_base` and incremented via `fetch_add(1, Ordering::Relaxed) + 1` on every emitted envelope.
     - **Synthesized backpressure `Status(Resyncing)` envelopes draw from the EXACT SAME per-`(source_provider, topic)` `AtomicU64` counter**, guaranteeing they never collide with connector envelopes and remain strictly monotonic!
3. **Backpressure policy (Keyed Per-Topic Quote Slot + Book Resync):**
   - For **`MarketQuote`** topics: `HostIngestPublisher` stores pending updates in a **keyed per-topic latest slot** (`HashMap<DataHubTopic, MarketTickEnvelope>` guarded by a short sync mutex + `tokio::sync::Notify`, never held across `.await`). If a newer quote arrives before the drain task sends the prior one, it overwrites the topic's slot (true per-topic last-value-wins without dropping or starving other topics) and increments `host_dropped_backpressure`.
   - For **`MarketBook` / `PredictionBook` / `PerpBook` / `*Trade` / `PerpStats`** topics: bounded per-topic queues (total aggregate cap `ingest_queue_capacity`, default `4_096`). If a book topic's queue fills, `HostIngestPublisher` drops queued deltas for that topic and enqueues a single synthesized `MarketTickPayload::Status(StreamStatusUpdate { state: Resyncing, .. })` with `FreshnessBadge::Stale` stamped from the **same** monotonic per-`(source_provider, topic)` sequence counter, so the desktop ring buffer sets `resyncRequired = true` cleanly (`SPEC-0006` §4.2.2) — never silently coalescing book deltas and never growing unbounded RAM.
   - **Host-internal snapshot request (A1):** in the same step, `HostIngestPublisher` raises a `datahub.request_snapshot` request internally for that book topic's connector, under the same per-topic 1 s rate limit as the op (§4.3.4). The connector therefore learns that its deltas were dropped and answers with a local-book snapshot (`SPEC-0007` A5), because the synthesized `Status(Resyncing)` alone never reaches it.
   - `OrderBookSnapshot` payloads exceeding `SHP1_MAX_BOOK_SNAPSHOT_LEVELS_PER_SIDE = 500` levels per side (1,000 total rows, Rule S3) are truncated to top-500 per side with `truncated: true` before `SHP1` framing (or persisted via Arrow IPC).
4. **IPC Forwarding (`FrameKind::DataHubEnvelope`):**
   - `HostIngestPublisher`'s drain task converts each `MarketTickEnvelope` into `sentinel_core::shp1::DataHubEnvelopeDto` (carrying the host-restamped `sequence`) and writes a `SHP1` `DataHubEnvelope` frame to every subscribed `Desktop` connection.
5. **Desktop Ingress (`HostDataHubBridge`, the `SPEC-0006` desktop host-bridge follow-up — §4.8 item 4):**
   - On the desktop side, `HostDataHubBridge` holds `broker.publisher()` (`BrokerPublisher`), decodes each `SHP1` `DataHubEnvelope` frame via `sentinel_core::shp1` back into `sentinel_core::MarketTickEnvelope`, and calls **`broker_publisher.publish(envelope).await`**.
   - From that point onward, **100%** of `SPEC-0006` runs unchanged: `DataHubBroker` validates topic/payload/sequence, coalesces into its bounded per-topic ring buffer (`16 ms` / `8 ms`), runs its `FreshnessPolicy` watchdog, and emits `SNF1` Arrow IPC frames to WebView `Channel`s.
   - `LoopbackProducer` remains restricted strictly to tests, benches, and explicit `cfg(debug_assertions)` offline-dev fallback when no host is attached.

#### 4.4.2 Demand-Driven Provider Orchestration & `SPEC-0025` Rosetta Stone Integration (`src/ingest/demand.rs`, `src/ingest/orchestrator.rs`, `src/ingest/resolver.rs`)

- **Demand tracking (`DemandTracker`):** maintains `BTreeMap<DataHubTopic, TopicDemand { ref_count: usize, linger_deadline: Option<Instant> }>`:
  - **`0 → 1` transition:** `ProviderOrchestrator` resolves the owning provider for `topic` using `ProviderRegistry` manifests + `provider_entitlements` in `StateStore` (e.g., `prediction:book:polymarket:*` → Polymarket WS; `perp:*:binance:*` → Binance Perps WS; `market:trade:<FIGI>` → Finnhub WS or `Brapi` poller depending on exchange/asset class; `macro:pit:FRED:*` → `FredAlfred` TET sync).
  - If the provider requires BYOK (`manifest.byok_required == true`) and either `VaultHost` is locked or no key is stored, the orchestrator does **not** retry in a tight loop; it immediately pushes **`FrameKind::HostEvent(HostEvent::ProviderHealthChanged { provider_id, state: VaultLocked | MissingCredential, .. })`** to connected `Desktop` clients and returns a structured status on `datahub.subscribe` / `provider.trigger_sync` (NEVER emitting a DataHub envelope on `ProviderHealth`).
  - **`1 → 0` transition:** starts `unsubscribe_linger_ms` (default 5 s). If no subscriber re-attaches before expiry, the orchestrator unsubscribes the symbol from the active WebSocket/poller and tears down idle connections cleanly.
  - **Connection disconnect cleanup:** if a desktop client disconnects, all its topic refs are automatically decremented so orphaned subscriptions never leak upstream connections or rate-limit quota.
  - **Demand does not show newcomers (A1):** the desktop forwards only `0 → 1` / `1 → 0` transitions, so a second panel that joins an already-live book topic never reaches `DemandTracker`. A panel that needs a base `BookSnapshot` is served by `datahub.request_snapshot` (§4.3.4), which never changes a ref-count: `DemandTracker` only tells whether the topic has active demand, and a request for a topic without it is ignored and counted.
- **Wave 2 / 3 / 4 Provider Coverage & `crates/sentinel-host/build.rs` Conditional Wiring:**
  - Because `sentinel-providers`'s own `build.rs` `cfg` flags do **not** propagate to downstream crates, `crates/sentinel-host/build.rs` probes `../sentinel-providers/src/stream/mod.rs`, `../sentinel-providers/src/global/mod.rs`, and `../sentinel-providers/src/rosetta/mod.rs` (using `std::io::Write` with `cargo::rustc-check-cfg` + `cargo::rustc-cfg` + `cargo::rerun-if-changed`, mirroring `crates/sentinel-providers/build.rs`) to emit `sentinel_has_stream`, `sentinel_has_global`, and `sentinel_has_rosetta` inside `sentinel-host`.
  - **Wave 2 (`SPEC-0004`, always linked):** **`FredAlfred`**, **`Bcb`**, **`Ibge`**, **`B3Cotahist`**, **`Brapi`** (exact merged struct names in `sentinel_providers::official` and `sentinel_providers::brapi`; sharing `ProviderRegistry`'s centralized `RateLimiter` instances and one shared `Arc<HttpGateway>`).
  - **Wave 3 (`SPEC-0007`, `#[cfg(sentinel_has_stream)]`):** Polymarket, Kalshi, Binance Perps, Hyperliquid Perps, Finnhub WS, plus `Recorder` initialized with `RecorderConfig { parquet_root: storage_config.parquet_root.clone(), .. }` so recorded `stream_*` Zstd/Parquet partitions land directly in `<data_root>/parquet/` without `sentinel-providers` importing `sentinel-storage`.
  - **Wave 4 (`SPEC-0010`, `#[cfg(sentinel_has_global)]`):** EODHD, Tiingo, SEC EDGAR (injecting `HostConfig::sec_edgar_user_agent`), CVM Dados Abertos.
- **Entity Resolution / Rosetta Stone Integration (`src/ingest/resolver.rs` — ALL 7 `SPEC-0025` §4.6 / `CS-5` Obligations):**
  - When `SPEC-0025` is compiled in (`#[cfg(sentinel_has_rosetta)]`), `sentinel-host` fulfills **all seven** `SPEC-0025` §4.6 / `CS-5` obligations:
    1. **Build the 3 live Rosetta gateways:** call `sentinel_providers::rosetta::register_rosetta_providers(&mut registry)` and construct `RosettaGateways { openfigi, gleif, opensanctions }` from those three manifests (OpenData.org is bulk-only with no REST gateway, so pass `opendata: None` until `SPEC-0025` `CS-10` lands), activating OpenFIGI's keyed rate-limit profile (`25 req / 6 s`, ≤100 jobs) **only** when an `openfigi` key is present in `VaultHost` (keyless `25 req / min`, ≤10 jobs otherwise). Because the vault is always locked at boot (§4.6.1, §4.6.2), the first build is always keyless; the keyed profile activates through the re-keying protocol below.
    2. **Inject vault keys as `SecretString`:** read `"openfigi"` and `"opensanctions"` (`key_name = "api_key"`) from `VaultHost` and pass them strictly as `Option<SecretString>` inside `RosettaConfig` (re-keying on `vault.unlock` / `vault.put_secret` / `vault.delete_secret` / `vault.lock` via the **rebuild-and-swap** protocol below; `sanctions_enabled = config.rosetta_sanctions_enabled`, default `false`; before storing an OpenSanctions key, surface `OPENSANCTIONS_BYOK_NOTICE` per `SPEC-0025` §4.3.4 / §4.6 item 2).
    3. **Own the single read-write `StateStore`:** `sentinel-host` holds the single read-write `StateStore` for all Rosetta entity-master writes (`apps/desktop` and `sentinel-mcp` remain read-only snapshot/delta readers).
    4. **Run `RosettaService` + bounded `maintenance_tick`:** open `RosettaService::open(state_store.clone(), gateways, None, rosetta_cfg, clock).await?` (held by `RosettaHost`, see re-keying below), and spawn a background maintenance task calling `service.maintenance_tick(config.rosetta_maintenance_budget_jobs).await` on an interval of `config.rosetta_maintenance_interval_ms` (**at most once per 10 s**, **`budget_jobs <= 1_000`**), pushing `HostEvent::RosettaDeltaAvailable { generation, .. }` when writes advance the generation.
    5. **Resolve at ingestion (Rule D1):** pass the host-owned `RosettaResolverHandle` (as `&dyn sentinel_core::EntityResolver`; it delegates to the **current** `service.index()` on every call, never a captured `Arc`, see re-keying below) to every `DataProvider::transform_data(raw, resolver)`. Any unresolved vendor symbols are resolved via `service.resolve_vendor_batch(&provider_id, &symbols).await` **before** publishing; ticks are NEVER published under raw vendor symbols, and unresolved drops increment `host_unresolved_symbol_drops`.
    6. **Expose `IdentityResolutionPort` over `SHP1`:** the `identity.resolve` handler dispatches `IdentityLookup` → `RosettaService::resolve(&lookup)` → `IdentityResolution` (converting via `sentinel_core::shp1::{IdentityLookupDto, IdentityResolutionDto}`). On the desktop side, the `SPEC-0006` desktop host-bridge follow-up (A4 or a dedicated Spec; NOT A2, and NOT A3, which is `SPEC-0025` CS-4) implements `IdentityResolutionPort` over `SHP1` and calls `commands::identity::attach_identity_port(&app_state, port)` **exactly once** (leaving `AppState`'s synchronous `EntityResolver` slot bound to `identity.index()` per `SPEC-0025` §4.5.1 — never blocking a Tokio worker with IPC behind a sync `EntityResolver`).
    7. **Feed connector identifiers:** forward B3 COTAHIST dated `(CODNEG, CODISI, date)` listings to `service.ingest_listing_history(&observations)` and SEC EDGAR / CVM identifiers (`CNPJ`, `CVM`, `CIK`) to `service.link_entity_identifiers(ids)`.
  - **Rosetta re-keying on vault state change (rebuild-and-swap — binding):** `SPEC-0025` §4.3.5 takes `RosettaConfig` and `RosettaGateways` only in `RosettaService::open` and offers no credential setter, so the host rebuilds the service and swaps it, mirroring the `LlmGateway` hot-swap of §4.5.2:
    - **Holder:** `RosettaHost` (`src/ingest/resolver.rs`) holds `service: std::sync::RwLock<std::sync::Arc<RosettaService<sentinel_storage::StateStore>>>` (never held across `.await`; callers clone the `Arc` and drop the guard immediately), `in_flight: std::sync::Arc<tokio::sync::Semaphore>` (one permit per async `resolve` / `resolve_vendor_batch` / `ingest_listing_history` / `link_entity_identifiers` call), `rekey: tokio::sync::Mutex<()>` (serializes rebuilds), and the maintenance task's `JoinHandle` plus a `tokio::sync::watch` cancel signal.
    - **`RosettaResolverHandle`:** a host-owned `Clone + Send + Sync` type implementing the synchronous `sentinel_core::EntityResolver`. Every method takes the read guard, clones `service.index()`, drops the guard and delegates. It never waits on `in_flight` (the index is read-only memory), so a sync `transform_data` never blocks on a rebuild; during the rebuild window it reads the old index, and after the swap the new one. Connectors and the `identity.resolve` handler receive only this handle or `RosettaHost`, **never** a captured `Arc<RosettaService>` or `Arc<SharedRosettaIndex>`.
    - **Triggers:** completion of `vault.unlock`, `vault.put_secret` / `vault.delete_secret` for provider `openfigi` or `opensanctions`, and `vault.lock` (after `VaultHost::lock()` returns).
    - **Protocol (under `rekey`):** (1) signal cancel and await the maintenance `JoinHandle` (the task checks the signal only between ticks, so an in-progress `maintenance_tick` commits its batch); (2) acquire all `in_flight` permits, so new async calls wait and in-flight calls finish on the old `Arc` (single-writer invariant, obligation 3: at most one instance writes at any time); (3) if `VaultHost::is_unlocked()`, read `openfigi` / `opensanctions` `"api_key"` via `get_secret_internal`; if locked, perform **zero** key reads; (4) rebuild `RosettaGateways` (keyed or keyless OpenFIGI profile) and `RosettaConfig`; (5) call `RosettaService::open(state_store.clone(), gateways, None, cfg, clock).await`, which reloads the snapshot from SQLite and therefore sees every write the old instance committed; (6) swap the `Arc` under a short write guard; (7) release the permits and respawn the maintenance task on the new `Arc`. The old `Arc` (with its gateways' zeroize-on-drop `SecretString` copies, its `SharedRosettaIndex` and its single-flight table) drops when its last clone drops.
    - **Failure:** if step 5 fails, the old `Arc` stays installed, permits are released, its maintenance task is respawned, a redacted error is logged, and `HostEvent::ProviderHealthChanged { provider_id: "openfigi", state: Degraded, .. }` is pushed. On `vault.lock`, a failed rebuild instead installs no keyed instance: the host retries the keyless rebuild with backoff and, until it succeeds, `RosettaHost` makes zero vendor calls: `identity.resolve` answers `IdentityResolution::Unavailable { reason }` and `resolve_vendor_batch` treats every symbol as unresolved (ticks dropped, `host_unresolved_symbol_drops` incremented), while the sync handle keeps serving the old read-only index, so a revoked key is never used after `vault.lock`.
  - **Compile-time fallback (`#[cfg(not(sentinel_has_rosetta))]`):** ONLY when `SPEC-0025` is not yet compiled into `sentinel-providers`, `HostRuntime` uses `CanonicalPassthroughResolver` (resolves already-canonical FIGIs, returns `Ok(None)` / `IdentityResolutionDto::NotFound` for unknown vendor tickers, never fabricates a FIGI).

#### 4.4.3 Single-Writer Analytical Persistence & Anti-Lock Architecture (`src/ingest/storage_writer.rs`)
- **Zero DuckDB file-lock contention & zero Windows rename hazard:** `AnalyticalStore::open` in `SPEC-0003` opens `analytical.duckdb` read-write (exclusive OS file lock). Because `apps/desktop` queries Parquet concurrently, `sentinel-host` **NEVER** opens `analytical.duckdb`; it persists ingested `ProviderOutput` batches exclusively through **`sentinel_storage::ParquetWriter`** (Cross-Spec Need **SA-9**, §4.8 item 3), which wraps the existing pure Arrow→Parquet content-addressed `persist_noclobber` partition writers inside `spawn_blocking` (identical atomic invariant to `SPEC-0003` and `SPEC-0007`'s recorder — creating unique content-addressed files so there is zero Windows rename-over-open-file hazard):
  - `ProviderOutput::OhlcvBars { figi, bars }` → `write_raw_ohlcv_parquet` (raw OHLCV only, Rule D3; tagged with **SA-7** `OhlcvProvenance { source_provider, known_at }`);
  - `ProviderOutput::CorporateActions(events)` → `write_corporate_actions_parquet`;
  - `ProviderOutput::MacroObservations(obs)` → `write_macro_vintages_parquet`;
  - Raw filing/snapshot payloads (SEC/CVM/RTN) → `write_immutable_snapshot` (SHA-256 content-addressed).
- **Zero >1,000-row IPC transfer (Rules S3/D4):** After persisting a batch, `sentinel-host` records the job transition in SQLite `ingestion_jobs` via **`StateStore::put_ingestion_job(IngestionJob { job_id, provider_id, status, updated_at })`** (exact merged API in `crates/sentinel-storage/src/state/mod.rs`, WAL mode `busy_timeout = 5 s`) and pushes a compact **`FrameKind::HostEvent(HostEvent::DataReady { job_id, provider_id, dataset, partition_paths, row_count, completed_at })`** control frame over `SHP1` (NEVER a DataHub `ProviderHealth` envelope). The desktop UI then reads the persisted partitions directly as zero-copy Arrow IPC via `SPEC-0006` §4.4 (`fetch_ohlcv_arrow` / `fetch_macro_pit_arrow`).

---

### 4.5 Exact Alignment with `SPEC-0012` Gap G1 — Vault Injection & Out-of-Process LLM Gateway (`src/vault/`, `src/llm/`)

Module layout: `src/vault/{mod.rs, host.rs, credentials.rs}` and `src/llm/{mod.rs, service.rs, budget.rs, audit.rs}`.

#### 4.5.1 Sole Vault Ownership & Zeroize-on-Drop Credential Bridges (`src/vault/`)
```rust
/// Sole holder of the unlocked AES-256-GCM BYOK vault in production (Rule S5).
/// Lock transitions never span `.await` (short sync RwLock clones `Option<Vault>` under an
/// in-flight semaphore permit so `lock()` deterministically drains borrows before returning).
pub struct VaultHost {
    state: sentinel_storage::StateStore,
    vault: std::sync::RwLock<Option<sentinel_storage::Vault>>,
    in_flight: std::sync::Arc<tokio::sync::Semaphore>, // MAX_PERMITS acquired by lock() to drain active clones
}

impl VaultHost {
    pub fn new(state: sentinel_storage::StateStore) -> Self;
    pub async fn unlock_passphrase(&self, passphrase: sentinel_storage::SecretString) -> Result<(), HostError>;
    pub async fn unlock_key_material(&self, material: sentinel_storage::SecretBytes) -> Result<(), HostError>;
    /// Immediately clears `Option<Vault>` (blocking new lookups) and awaits active in-flight
    /// borrow permits so the final `Arc<Zeroizing<[u8; 32]>>` drops and zeroes the master key.
    pub async fn lock(&self);
    pub fn is_unlocked(&self) -> bool;
    pub async fn put_secret(&self, provider_id: &sentinel_core::ProviderId, key_name: &str, secret: sentinel_storage::SecretString) -> Result<(), HostError>;
    pub async fn delete_secret(&self, provider_id: &sentinel_core::ProviderId, key_name: &str) -> Result<(), HostError>;
    pub async fn list_metadata(&self) -> Result<Vec<sentinel_storage::SecretMetadata>, HostError>;
    /// Internal-only accessor used strictly by `VaultCredentialSource`, `VaultProviderCredentials`,
    /// and Rosetta key injection. NEVER exposed over IPC.
    pub(crate) async fn get_secret_internal(
        &self,
        provider_id: &sentinel_core::ProviderId,
        key_name: &str,
    ) -> Result<Option<sentinel_storage::SecretString>, HostError>;
}
```

- **Deterministic master-key zeroization on `lock()`:** Because `sentinel_storage::Vault` is `Clone` holding `Arc<Zeroizing<[u8; 32]>>`, every `get_secret_internal` / `put_secret` / `delete_secret` / `list_metadata` acquires a single permit from `self.in_flight` before briefly reading `self.vault` (never holding the `RwLock` across `.await`) and drops the `Vault` clone before releasing the permit. `VaultHost::lock()` sets `*vault = None` immediately so no new caller can clone `Vault`, then acquires all `MAX_PERMITS` on `self.in_flight` (draining every active borrow cleanly) before returning, ensuring the last `Arc<Zeroizing<[u8; 32]>>` drops and zeroes memory deterministically.
- **`VaultCredentialSource` (implements `sentinel_llm::CredentialSource` per `SPEC-0012` §4.4):**
  1. Invoked **per LLM request** (no long-lived plaintext cache in `LlmGateway`), so key rotation, deletion, or `vault.lock` takes effect immediately on the next call.
  2. Maps `VaultKeyName { provider_id, key_name }` to a validated `sentinel_core::ProviderId` using the reconciled `SPEC-0012` A1 naming convention (§4.8 item 2: `"llm_anthropic"`, `"llm_openai"`, `"llm_gemini"`, `"llm_vertex_gemini"`, `"llm_openrouter"`, matching `[a-z0-9_-]`).
  3. If `VaultHost` is locked, returns `Ok(None)` (causing `LlmGateway` to skip cloud routes with `SkipReason::MissingCredential` while still allowing keyless `Loopback` local models like Ollama/llama.cpp to succeed).
  4. Copies `sentinel_storage::SecretString::expose_secret()` directly into `sentinel_providers::http::SecretString::new(...)` → `sentinel_llm::ApiKey::from_secret(...)` and immediately drops the storage `SecretString` (both buffers are `Zeroizing<String>`).
  5. For Vertex AI (`key_name == "access_token"`), decodes `{ "token": "...", "expires_at": "<RFC3339>" }` into `sentinel_llm::Credential::BearerToken { token, expires_at }` (zeroizing the intermediate buffer; note Vertex bearer tokens expire in ~1 h, so expired tokens surface `MissingCredential` cleanly rather than retrying with stale tokens).
- **`VaultProviderCredentials` (feeds `sentinel-providers` BYOK connectors & Rosetta):**
  - Bridges `VaultHost::get_secret_internal(&provider_id, "api_key")` (and Kalshi `"key_id"` / `"private_key_pem"`, matching `SPEC-0007` RSA-PSS/SHA-256 auth signing) into `sentinel_providers::http::SecretString` on connector activation/re-key, immediately zeroizing the storage copy.
  - **URL-query scrubbing (Rule S5):** Because Finnhub WS passes its API token in the URL query string, `sentinel-host`'s tracing/error redaction layer MUST scrub query parameters (`?token=...`, `&apikey=...`, `&api_token=...`) from every transport error string and log event before emitting or returning `FrameKind::Error`.
  - Because `EgressPolicy::check` runs **before** `CredentialSource::credential` in `SPEC-0012` §4.7, a cloud-denied request (`PrivateDocument`, `PortfolioData`, or `PrivacyMode::LocalOnly`/`Offline`) NEVER even reads the vault!

#### 4.5.2 Out-of-Process LLM Service, Persistent Host Budgets & Egress Audit (`src/llm/`)
- **`LlmService`** holds `gateway: std::sync::RwLock<std::sync::Arc<sentinel_llm::LlmGateway>>` (never held across `.await`; handlers clone the `Arc<LlmGateway>` and drop the guard immediately), constructed via `LlmGatewayBuilder::new(registry, config).credentials(vault_cred_source).transport(transport).usage_sink(usage_sink).clock(clock).build()?`:
  - **Config hot-swap (`llm.update_config`):** Because `SPEC-0012` `LlmGateway` has no mutable config setter, `llm.update_config` validates the new `RoutingConfig`, builds a fresh `Arc<LlmGateway>` sharing the same `VaultCredentialSource`, transport, `HostUsageSink`, and `Clock`, and atomically swaps the `Arc` inside `self.gateway` (in-flight streams finish cleanly on the prior `Arc`).
  - **Production transport:** `ReqwestLlmTransport` (`SPEC-0012` §4.6).
  - **Test/CI transport:** `RecordedTransport` / `ScriptedLlmTransport` injected via `HostRuntimeBuilder::llm_transport(...)` — zero live network calls in tests.
- **Host-level Rate & Spend Budgets (`src/llm/budget.rs` — Persisted Across Restarts):**
  - In addition to `SPEC-0012`'s per-request `BudgetCap` and run-scoped `BudgetLedger`, `LlmService` enforces:
    1. A host-wide daily `BudgetLedger` capped at `HostConfig::llm_daily_budget_micro_usd` (rolls over at UTC midnight via injected `Clock`);
    2. A stricter sub-ledger for `ClientRole::Squant` capped at `HostConfig::llm_squant_daily_budget_micro_usd` (protecting against runaway notebook loops in `sq.ai`, `SPEC-0018` §4.5);
    3. A host-level request-rate token bucket (`llm_max_requests_per_minute`) per client role.
  - **Client role correlation via `LlmCallRecord.tag`:** Because `SPEC-0012`'s `LlmCallRecord` has no dedicated `client_role` field, `LlmService` stamps every outgoing `LlmRequest.tag` with a reserved structured prefix: `"role:<desktop|squant|admin>|"` followed by any caller-provided tag (truncated/sanitized to `[a-zA-Z0-9_.:|-]`). Both `SA-10` SQLite queries and the JSONL fallback parse this prefix to attribute spend per role accurately.
  - **Boot hydration (anti-crash-loop ceiling bypass):** At startup, `LlmService` hydrates both daily ledgers for the current UTC day from `StateStore::llm_spend_micro_usd_since` (when `SA-10` is present) OR by **scanning and re-summing today's UTC lines in `<data_root>/host/llm_audit.jsonl`** (when using the JSONL fallback). A crash/restart loop can NEVER reset daily spend ceilings!
  - Exceeding any host budget rejects the request pre-flight with `LlmErrorClass::BudgetExceeded` and **zero** upstream calls.
- **Data-Class & Egress Enforcement (Final Authority):**
  - `LlmService` accepts `DataClass` (`Synthetic`, `UserConversation`, `PublicDocument`, `PrivateDocument`, `PortfolioData`) from the client, enforces a floor for `ClientRole::Squant` (rejecting `Synthetic` downgrade on `sq.ai` calls — minimum `UserConversation`, or `PortfolioData` whenever sample rows are attached), and delegates to `LlmGateway`'s `EgressPolicy::check(data_class, locality)` as the single authoritative gate.
- **`HostUsageSink` (`src/llm/audit.rs` — implements `sentinel_llm::UsageSink`):**
  - `record(&self, record: LlmCallRecord)` is strictly non-blocking: it performs `try_send` onto a bounded `tokio::sync::mpsc` channel (capacity `1_024`).
  - A background drain task persists every `LlmCallRecord` (call id, timestamp, role-tagged `tag`, task, data class, model, model_reported, locality, attempt, fallback_index, outcome, latency_ms, ttft_ms, usage tokens, cost_micro_usd, prompt_fingerprint — and `captured_prompt` ONLY if `PromptCapture::RedactedFull` was explicitly enabled) into SQLite `llm_audit` via `SA-10` (or bounded `0600` JSONL fallback at `<data_root>/host/llm_audit.jsonl` until `SA-10` lands).
  - **Fail-closed audit completeness:** if the audit channel is full or persistence fails, new `llm.stream` / `llm.complete_structured` calls are rejected with `AUDIT_BACKPRESSURE` (retryable) until drained (mirrors `SPEC-0014` §4.10).
- **Exact `SPEC-0018` Alignment (`SquantHostConfig.llm_gateway_endpoint`):**
  - `SPEC-0018` §4.1's `GatewayIpcClient` connects to the exact Windows Named Pipe / Unix Domain Socket served by `sentinel-host`, reuses `sentinel_core::shp1` for framing/DTOs, authenticates with `ClientRole::Squant` + `K_squant`, and maps:
    - `LlmPort::profiles()` → `llm.list_profiles`
    - `LlmPort::stream(req)` → `llm.stream` (`Started` / `TextDelta` → `LlmChunk::Delta`, `Usage` → `LlmChunk::Usage`, `Finished` → `LlmChunk::Done`, `Error` → `LlmChunk::Error`)
    - `LlmPort::cancel(id)` → `llm.cancel`
  - `sq.ai.complete_json` maps directly to `llm.complete_structured`.
  - Python workers NEVER see the pipe/socket path, `K_squant`, or any BYOK key (`SPEC-0009` §4.7).

---

### 4.6 Process Supervision, Lifecycle, Health Heartbeat & Crash Recovery (`src/lifecycle.rs`)

#### 4.6.1 Host-Side Lifecycle & Parent-Death Safety (Zero `unsafe`, Zero Windows `stdin` Hang)
1. **Boot sequence:**
   - Parse CLI → reject `--mode daemon` on Windows & require `--ipc-endpoint` in `supervised` mode → validate `--data-root` & `HostConfig` → read 32-byte `session_token` (`--auth-token-stdin` or Unix `0600` `--auth-token-file`) → open `StateStore` (WAL) & `ParquetWriter` (`SA-9`) → advance & persist `boot_epoch_ms` → construct locked `VaultHost`, `ProviderRegistry`, `RosettaHost` with an initial **keyless** `RosettaService` (when `sentinel_has_rosetta`; re-keyed by rebuild-and-swap on vault state change, §4.4.2), `LlmService` (hydrating daily spend from `SA-10` or JSONL), `HostIngestPublisher`, `ProviderOrchestrator` → bind `SHP1` listener (`first_pipe_instance(true)` / `0600` UDS with `sun_path <= 100`) → emit structured readiness log on stderr & enter accept loop.
2. **Cross-platform parent-death watchdog (supervised mode — NO `tokio::io::stdin` hang!):**
   - `tokio::io::stdin` uses an uncancellable blocking read inside Tokio's blocking pool that can hang runtime shutdown on Windows when `host.shutdown` or `SIGINT`/`SIGTERM` fires while `stdin` is still open.
   - Therefore, after reading the single token line synchronously from `std::io::stdin()`, `sentinel-host` spawns a **dedicated `std::thread::Builder::new().name("stdin-eof-watchdog").spawn(...)`** (outside the Tokio runtime) that reads `stdin` until EOF (`0` bytes or error) and sends on a `tokio::sync::oneshot` / cancels a shutdown watch channel.
   - When `host.shutdown` or `SIGINT`/`SIGTERM` triggers teardown while the watchdog thread is blocked on `stdin`, the main thread completes ordered teardown and calls **`runtime.shutdown_timeout(Duration::from_millis(config.shutdown_grace_ms))`** followed by `std::process::exit(0)` (never waiting on the detached `stdin` OS thread), guaranteeing the `< 5 s` shutdown bound on Windows, Linux, and macOS with zero `unsafe` FFI!
3. **Health heartbeat & control events (`SHP1` `Heartbeat` + `HostEvent` — NEVER DataHub `ProviderHealth`):**
   - Every `heartbeat_interval_ms` (default `5_000 ms`), the host emits a **`FrameKind::Heartbeat`** control frame (`HeartbeatPayload { uptime_ms, rss_mb, vault_unlocked, active_subscriptions, active_llm_streams, provider_states, sent_at }`) on every active `Desktop` connection, sampling `rss_mb` via `memory_stats::memory_stats()` (`physical_mem as f64 / (1024.0 * 1024.0)`).
   - On every provider state change (`Healthy`, `Degraded`, `MissingCredential`, `VaultLocked`, `RateLimited`, `Offline`), batch persistence completion (`DataReady`), vault lock/unlock (`VaultStateChanged`), or Rosetta generation bump (`RosettaDeltaAvailable`), the host pushes an unsolicited **`FrameKind::HostEvent`** frame (`request_id = 0`) to every active `Desktop` connection.
   - **Desktop staleness cutoff:** If the desktop supervisor observes `> 15_000 ms` (`3 × heartbeat_interval_ms`) without a `FrameKind::Heartbeat` or hits pipe/socket EOF, it transitions host-fed topics to `Stale` (`S`) via `DataHubBroker`'s freshness rules and initiates recovery.
4. **Graceful shutdown (bounded `shutdown_grace_ms = 5_000 ms`):**
   - Triggered by `SIGINT`/`SIGTERM`, `host.shutdown` (`Desktop`/`Admin`), or `stdin` EOF (`supervised`).
   - Ordered teardown:
     1. Stop accepting new IPC connections and reject new requests with `HOST_SHUTTING_DOWN`.
     2. Cancel all active `ProviderOrchestrator` and `RosettaService` `maintenance_tick` tasks and flush `SPEC-0007` `Recorder` open Parquet buffers cleanly (atomic `persist_noclobber` — zero corrupt Parquet files).
     3. Abort in-flight `LlmGateway` futures (dropping `reqwest` streams and settling `BudgetLedger` reservations).
     4. Drain `HostUsageSink` audit channel (bounded 2 s wait).
     5. Call `vault_host.lock().await` (draining active borrows and zeroizing the master key) and zeroize `session_token` + derived `K_*` sub-keys.
     6. Remove Unix domain socket file (if Unix), call `runtime.shutdown_timeout(...)`, and exit with code `0`.

#### 4.6.2 Desktop Supervisor Recovery Contract (Implemented in the `SPEC-0006` Desktop Host-Bridge Follow-Up, Tested in `sentinel-host` Harness)
- **Explicit endpoint:** The desktop supervisor ALWAYS generates a fresh session endpoint and passes `--ipc-endpoint <NAME_OR_PATH>` explicitly alongside `--mode supervised --auth-token-stdin` (zero stderr log parsing).
- **Restart backoff:** `250 ms → 500 ms → 1_000 ms → 2_000 ms → 5_000 ms → 10_000 ms` (±20% jitter).
- **Circuit breaker:** **5 crashes within 60 s** transitions supervisor state to `Faulted` (stops automatic restart loop; surfaces recoverable banner; local read-only Parquet/DuckDB queries and SQuant local compute continue unaffected). Staying healthy for ≥ `60 s` resets the crash counter.
- **Re-sync, sequence continuity & security on restart:** On restart, the supervisor generates a **fresh** 256-bit `session_token` and replays active `DataHubBroker` subscriptions (`datahub.subscribe`) to restore live streams. Because `HostIngestPublisher` re-stamps `sequence` from the monotonically persisted `boot_epoch_ms` (§4.4.1), the very first post-restart envelope is strictly greater than `DataHubBroker`'s pre-crash high-water mark and is **accepted with zero `dropped_out_of_order`**. Because plaintext passphrases are NEVER cached on disk or in desktop memory, `vault_unlocked` resets to `false` after a crash until the user unlocks again.

---

### 4.7 Crate Dependencies & License Hygiene (Rule S6)

All dependencies in `crates/sentinel-host/Cargo.toml` MUST pass the unchanged `deny.toml`, use `jiff` 1.x (banning `chrono` as a **direct** dependency — `chrono` is permitted transitively ONLY via the `arrow-*`/`parquet` ecosystem), and declare **zero** direct HTTP client, HTTP server, DB driver, or Tauri/UI crates. `crates/sentinel-core/Cargo.toml` adds **ZERO** dependencies (`src/shp1.rs` uses `std` + core's existing `serde` only).

| Crate | Version / Source | License | Purpose |
|---|---|---|---|
| `sentinel-core` | workspace | — | Canonical domain types, `DataHubTopic`, `DataHubPublisher`, `DataHubSink`, `EntityResolver`, shared **`shp1`** codec & DTOs |
| `sentinel-storage` | workspace | — | `Vault`, `StateStore`, `ParquetWriter` (`SA-9`), `OhlcvProvenance` (`SA-7`), `StorageConfig` |
| `sentinel-providers` | `path = "../sentinel-providers"` | — | `ProviderRegistry`, `HttpGateway`, `SecretString`, Wave 2/3/4 connectors, `RosettaService` (`SPEC-0025`) |
| `sentinel-llm` | `path = "../sentinel-llm"` | — | `LlmGateway`, `CredentialSource`, `UsageSink`, `ModelRegistry`, `RoutingConfig` |
| `tokio` | `1.54` (`rt-multi-thread`, `macros`, `net`, `io-util`, `sync`, `time`, `signal`) | MIT | Async runtime, Named Pipes / Unix Domain Sockets, signals |
| `futures-util` | `0.3` (`std`) | MIT OR Apache-2.0 | Driving `LlmStream` (`StreamExt`) |
| `serde` / `serde_json` | workspace | MIT OR Apache-2.0 | `SHP1` control DTOs |
| `sonic-rs` | `0.5` | Apache-2.0 | Fast JSON parsing for `SHP1` hot frames |
| `toml` | `1.2.3` | MIT OR Apache-2.0 | `host.toml` configuration |
| `jiff` | `1.1` (`default-features = false`, `std`, `serde`) | Unlicense OR MIT | Timestamps, UTC midnight budget rollover (never direct `chrono`) |
| `sha2` | `0.11.3` | MIT OR Apache-2.0 | HMAC-SHA256 mutual handshake & sub-key derivation |
| `hmac` | `0.13` *(already `0.13.0` in `Cargo.lock`, pairs with `sha2 0.11.3`)* | MIT OR Apache-2.0 | Constant-time MAC verification for `SHP1` handshake |
| `subtle` | `2.6` | BSD-3-Clause | Constant-time equality checks |
| `zeroize` | `1.9` (`derive`) | Apache-2.0 OR MIT | Zeroize-on-drop session tokens, sub-keys, binary-secret frame buffers |
| `getrandom` | `0.3` | MIT OR Apache-2.0 | Cryptographic nonces for `SHP1` mutual challenge-response |
| `hex` | `0.4` | MIT OR Apache-2.0 | Hex encoding/decoding of nonces, MACs, session tokens |
| `memory-stats` | `1.2` | MIT OR Apache-2.0 | Safe, zero-`unsafe` cross-platform RSS (`physical_mem`) for `Heartbeat.rss_mb` & §5 RAM tests |
| `thiserror` | `2.0.21` | MIT OR Apache-2.0 | Typed `HostError` |
| `tracing` / `tracing-subscriber` | `0.1.44` / `0.3.23` (`env-filter`, `fmt`) | MIT | Structured redacted stderr telemetry |
| *dev:* `tempfile`, `criterion` | `3`, `0.8.2` | MIT / Apache-2.0 | Temp data roots, `SHP1` & ingest latency benches |

---

### 4.8 Cross-Spec Needs (Pre-Flight & Downstream Amendments — NOT Owned by `SPEC-0026`)

Root `Cargo.toml`, `tools/check_deps.py`, `Cargo.lock` sync, and `crates/sentinel-core/src/shp1.rs` are **owned directly by `SPEC-0026`** (§2, §4.1, §4.3.3). The remaining governance and cross-crate amendments belong to the **Architect**, **`SPEC-0012` A1**, **`SPEC-0003` A2**, **the `SPEC-0006` desktop host-bridge follow-up** (A4 or a dedicated Spec; `SPEC-0006` A3 is reserved for `SPEC-0025` CS-4), **`SPEC-0015`**, **`SPEC-0018`**, and **`SPEC-0025`**:

1. **Closed Workspace Map Governance (`/AGENTS.md` §2 + `crates/sentinel-host/AGENTS.md` — Architect + Human ADR, Pre-Flight):**
   - Authorize `crates/sentinel-host/` in `/AGENTS.md` §2 as Sentinel's out-of-process composition host runtime (closing Open Risk `R2` and Gap `G1`).
   - Author `crates/sentinel-host/AGENTS.md` documenting its role as sole vault holder, zero UI/Tauri imports, zero direct HTTP/DB/chrono declarations, and zero TCP listeners.
2. **`SPEC-0012` Amendment A1 (VaultKeyName Reconciliation & Config Rebuild — Pre-Flight):**
   - Rename `vault_key.provider_id` in `SPEC-0012` §4.3–§4.4 manifests from dotted `"llm.anthropic"` / `"llm.openai"` / `"llm.gemini"` / `"llm.vertex_gemini"` / `"llm.openrouter"` to `[a-z0-9_-]` forms (`"llm_anthropic"`, `"llm_openai"`, `"llm_gemini"`, `"llm_vertex_gemini"`, `"llm_openrouter"`), because merged `sentinel_core::ProviderId::new` rejects `.` and `Vault::get_secret` takes `&ProviderId`.
   - Document that `LlmGateway` has no mutable config hot-swap setter, so `sentinel-host`'s `llm.update_config` rebuilds `Arc<LlmGateway>` atomically (§4.5.2).
3. **Storage Amendments (`SPEC-0003` Amendment A2 — Pre-Flight):**
   - **SA-1 (`AnalyticalReader`, Hard Pre-Flight, shared with `SPEC-0014`):** lock-free in-memory DuckDB reader over immutable Parquet so `apps/desktop` and `sentinel-mcp` never contend on `analytical.duckdb`.
   - **SA-7 (`OhlcvProvenance`, Hard Pre-Flight):** provenance metadata (`source_provider`, `known_at`) passed to `write_raw_ohlcv_parquet` (§4.4.3).
   - **SA-9 (`ParquetWriter`, Hard Pre-Flight):** expose `sentinel_storage::ParquetWriter::new(parquet_root: PathBuf)` wrapping the existing content-addressed `persist_noclobber` Parquet partition writers (`write_raw_ohlcv_parquet`, `write_corporate_actions_parquet`, `write_macro_vintages_parquet`, `write_extracted_kpis_parquet`, `write_immutable_snapshot`) without opening `analytical.duckdb`, guaranteeing zero DuckDB file-lock conflicts and zero Windows rename hazards.
   - **SA-10 (`migrations/NNNN_llm_audit.sql`, Soft Pre-Flight):** SQLite table `llm_audit` + `StateStore::append_llm_audit(&LlmAuditRecord)` + `StateStore::llm_spend_micro_usd_since(role_prefix, since)` for persistent `HostUsageSink` audit & daily spend ceilings (soft: `SPEC-0026` falls back cleanly to `0600` JSONL `<data_root>/host/llm_audit.jsonl` with boot re-summing until `SA-10` merges).
4. **Desktop Shell Supervisor & `HostDataHubBridge` (the `SPEC-0006` desktop host-bridge follow-up: Amendment A4 or a dedicated Desktop Host-Bridge Spec — NOT A2, and NOT A3, which is reserved for `SPEC-0025` CS-4):**
   - **Merge order (binding):** `SPEC-0006` A3 (`SPEC-0025` CS-4) → `SPEC-0025` desktop hunks (`attach_identity_port` exists) → the `SPEC-0006` desktop host-bridge follow-up (calls `attach_identity_port` exactly once). The follow-up is sequenced after both `SPEC-0025` and `SPEC-0026`; it consumes `attach_identity_port` and never defines it, so no cycle exists.
   - Add `apps/desktop/src-tauri/src/host/` implementing:
     - child-process launcher/supervisor for `sentinel-host serve --mode supervised --ipc-endpoint <ENDPOINT> --auth-token-stdin` (always passing `--ipc-endpoint` explicitly) with exponential backoff + 5-in-60s circuit breaker;
     - `SHP1` client (`tokio` Named Pipe / `UnixStream`, zero HTTP crates, reusing `sentinel_core::shp1`) authenticating as `ClientRole::Desktop`;
     - `HostDataHubBridge` feeding decoded `MarketTickEnvelope`s straight into `DataHubBroker::publisher()` (`BrokerPublisher`), forwarding `0 → 1` / `1 → 0` topic demand, and consuming `FrameKind::Heartbeat` and `FrameKind::HostEvent` (`ProviderHealthChanged`, `DataReady`, `VaultStateChanged`, `RosettaDeltaAvailable`);
     - supplying the `BaseRequestSink` of the `SPEC-0006` A6.1 base-request pump, which loops on the broker's base-wanted accessor (`SPEC-0006` §4.2.2, A6): the pump awaits `DataHubBroker::base_requests_notified()`, stops when `DataHubBroker::is_closed()` (`close()` stores a single wake-up) and hands each topic returned by `take_base_requests()` to the sink, which sends one `datahub.request_snapshot` per topic (A1, §4.3.4). This sink replaces the A6.1 no-op (A1.1);
     - rerouting `list_byok_metadata` and `StorageHealthDto.vaultUnlocked` (which currently read the desktop's own `RwLock<Option<Vault>>`) to host `vault.list_metadata` / `Heartbeat.vault_unlocked`;
     - desktop `IdentityResolutionPort` implementation over `SHP1` (`identity.resolve`) attached **exactly once** via `commands::identity::attach_identity_port(&app_state, port)` (`SPEC-0025` §4.5.1 / `CS-5`);
     - populating `SquantHostConfig.llm_gateway_endpoint` + redacted `k_squant`;
     - Tauri sidecar bundling of the `sentinel-host` binary.
5. **`SPEC-0015` §4.9 Amendment (`SquantHostConfig`):**
   - `SquantHostConfig` currently defines only `llm_gateway_endpoint: Option<String>`. Add a redacted `Option<SquantAuthKey>` (wrapping `Zeroizing<[u8; 32]>`, whose `Debug` prints `"[REDACTED]"`) to carry `K_squant` from the desktop supervisor into `sentinel-squant`.
6. **`SPEC-0018` §4.1 Amendment (`GatewayIpcClient` HMAC Dependency):**
   - `SPEC-0018` §4.1 states "no new dependency", but `GatewayIpcClient` requires HMAC-SHA256 for the `SHP1` mutual handshake. Amend `SPEC-0018` §4.1 to allow `sha2 0.11.3` + `hmac 0.13` + `subtle 2.6` (already in `Cargo.lock`, zero new transitive crates) in `crates/sentinel-squant/Cargo.toml` (reusing `sentinel_core::shp1` for framing/DTOs), OR implement a 25-line std-only RFC 2104 HMAC-SHA256 helper.
7. **`SPEC-0025` `CS-5` Alignment (Soft Compile-Time Integration):**
   - `SPEC-0026` satisfies all 7 `SPEC-0025` §4.6 obligations in §4.4.2 when `sentinel_has_rosetta` is active; desktop `attach_identity_port` wiring is routed to the `SPEC-0006` desktop host-bridge follow-up (item 4 above), which merges after `SPEC-0006` A3 (`SPEC-0025` CS-4) and the `SPEC-0025` desktop hunks.

---

## 5. Performance & RAM Budget

All latency and throughput budgets are measured offline in `crates/sentinel-host/benches/host_ipc_bench.rs` (Criterion) over real OS local IPC (Named Pipe on Windows / Unix Domain Socket on Linux/macOS) with `RecordedTransport` / synthetic producers.

**Baseline & Regression Rule:** On the initial `SPEC-0026` PR (when no prior baseline exists), the Criterion and RSS runs **establish the first recorded baseline** in `.sentinel/handoff.json` and MUST satisfy every absolute ceiling below. All subsequent PRs MUST NOT regress by more than **`+10%`** against that recorded baseline.

- **`SHP1` envelope push latency (`HostIngestPublisher::publish` → OS local IPC → mock `BrokerPublisher::publish`):** **< 0.25 ms p95** for single `QuoteSnapshot` / `OrderBookDelta` frames at **500 ticks/s** across 12 canonical topics (leaves >96% of `SPEC-0006`'s `8.33 ms` / `16.67 ms` UI budget untouched).
- **Sustained ingest throughput:** **≥ 5,000 envelopes/s** over a single `SHP1` connection with zero heap growth under backpressure.
- **Mutual handshake latency (`Hello` → `Ready`):** **< 5 ms p95**; cold host startup to `SHP1` listening (excluding Argon2id vault unlock): **< 50 ms**.
- **Vault credential lookup overhead (per LLM call, AES-256-GCM decrypt + `Zeroizing` bridge):** **< 0.5 ms p95** (aligned with `SPEC-0003` `vault_roundtrip` baseline of `0.105 ms p95`).
- **LLM proxy streaming overhead (excluding upstream network, `ScriptedLlmTransport` → `LlmGateway` → `SHP1` → `Squant` client):** **< 1.5 ms p95** before first token (within `SPEC-0018`'s `< 50 ms` SQuant budget and `< 2 ms` `sq.ai` host round-trip budget).
- **RAM budget & deterministic measurement procedure (part of Sentinel's 1,500 MB aggregate operational SLA):**
  - Measured in a dedicated release-mode offline integration test (`cargo test -p sentinel-host --release --test ram_budget -- --ignored --nocapture`) spawning a real `sentinel-host` child process and reading `HeartbeatPayload.rss_mb` (sourced from `memory_stats::memory_stats()?.physical_mem` — `/proc/self/statm` on Linux, `task_info` on macOS, `GetProcessMemoryInfo` `WorkingSetSize` on Windows):
  - Idle `sentinel-host` RSS (locked vault, 0 active streams): **< 35 MB**.
  - Active `sentinel-host` RSS (12 live streaming topics at 500 ticks/s + `LlmGateway` + `ParquetWriter` + bounded 4,096-envelope ingest queue): **< 96 MB**.
- **Graceful shutdown:** **< 5,000 ms** hard ceiling (target **< 500 ms** idle/normal).

---

## 6. Deterministic Verification Commands

Run every command from the worktree root and record literal outputs in `.sentinel/handoff.json` (schema `.sentinel/handoff-template.json`). Every command below MUST exit with code `0`:

```bash
cargo check --workspace --all-targets
cargo clippy --workspace --all-targets -- -D warnings
cargo test -p sentinel-core shp1::
HTTP_PROXY=http://127.0.0.1:9 HTTPS_PROXY=http://127.0.0.1:9 NO_PROXY=127.0.0.1,localhost cargo test -p sentinel-host
cargo test -p sentinel-host --release --test ram_budget -- --ignored --nocapture
cargo bench -p sentinel-host --no-run
cargo bench -p sentinel-host --bench host_ipc_bench
cargo deny check
python3 tools/check_deps.py --self-test
python3 tools/check_deps.py
python3 - <<'PY'
import json, subprocess
# encoding="utf-8" + --filter-platform for the 3 desktop targets, exactly as tools/check_deps.py does
# (a cp1252 Windows locale cannot decode cargo metadata; mobile-only edges must not cause false positives).
cmd = ["cargo", "metadata", "--format-version", "1"]
for triple in ("x86_64-pc-windows-msvc", "x86_64-unknown-linux-gnu", "aarch64-apple-darwin"):
    cmd += ["--filter-platform", triple]
m = json.loads(subprocess.check_output(cmd, text=True, encoding="utf-8"))
names = {p["id"]: p["name"] for p in m["packages"]}
host = next(p["id"] for p in m["packages"] if p["name"] == "sentinel-host")
edges = {
    n["id"]: [
        d["pkg"]
        for d in n.get("deps", [])
        if any(k.get("kind") is None for k in d.get("dep_kinds", []))
    ]
    for n in m["resolve"]["nodes"]
}
seen, stack, rev = {host}, [host], {}
while stack:
    cur = stack.pop()
    for nxt in edges.get(cur, []):
        rev.setdefault(nxt, set()).add(names[cur])
        if nxt not in seen:
            seen.add(nxt)
            stack.append(nxt)
banned = {"tauri", "axum", "aws-lc-rs", "webpki-roots"}
found = sorted({names[i] for i in seen if names[i] in banned})
assert not found, f"HOST_TREE_BANNED:{found}"
bad_chrono = sorted({
    parent
    for i in seen
    if names[i] == "chrono"
    for parent in rev.get(i, set())
    if not (parent.startswith("arrow-") or parent == "parquet")
})
assert not bad_chrono, f"HOST_TREE_NON_ARROW_CHRONO:{bad_chrono}"
print("HOST_TREE_CLEAN_OK")
PY
python3 -c "import pathlib, re; toml=pathlib.Path('crates/sentinel-host/Cargo.toml').read_text(encoding='utf-8'); bad=re.findall(r'(?m)^(reqwest|hyper|ureq|tokio-tungstenite|duckdb|rusqlite|tauri|tauri-specta|axum|actix-web|warp|tiny_http|poem|salvo|chrono)\s*=', toml); assert not bad, f'DIRECT_FORBIDDEN_DEP:{bad}'; print('HOST_CARGO_TOML_CLEAN_OK')"
python3 -c "import pathlib, re; paths=list(pathlib.Path('crates/sentinel-host/src').rglob('*.rs'))+[pathlib.Path('crates/sentinel-core/src/shp1.rs')]; bad=[str(p) for p in paths if re.search(r'\b(TcpListener|TcpStream|unsafe\s*\{|println!\s*\(|eprintln!\s*\(|dbg!\s*\()', p.read_text(encoding='utf-8'))]; assert not bad, f'HOST_HYGIENE:{bad}'; print('HOST_SRC_HYGIENE_OK')"
python3 -c "import pathlib; bad=[str(p) for p in pathlib.Path('crates/sentinel-host').rglob('provider.toml')]; assert not bad, f'STRAY_PROVIDER_TOML:{bad}'; print('HOST_NO_PROVIDER_TOML_OK')"
python3 tools/sentinel_progress.py --local
git checkout -- docs/progress.json docs/history.jsonl docs/progress.html 2>/dev/null || true
git diff --name-only origin/main...HEAD
```

---

## 7. Binary Acceptance Criteria

Every criterion MUST evaluate unambiguously to PASS or FAIL:

- [ ] **Rule S1 & Dependency Isolation:**
  - `python3 tools/check_deps.py --self-test` exits `0` and prints `CHECK_DEPS_SELF_TEST_OK 34 cases` (including cases 31–34 for `sentinel-host`).
  - `python3 tools/check_deps.py` exits `0` and prints `CHECK_DEPS_OK 10 workspace members satisfy Rule S1 (direct + transitive)`.
  - `HOST_CARGO_TOML_CLEAN_OK` exits `0`: `crates/sentinel-host/Cargo.toml` declares **zero** direct HTTP client, HTTP server, DB driver, Tauri/UI, or `chrono` dependencies.
  - `HOST_TREE_CLEAN_OK` exits `0` on both Windows and Unix (decoding `cargo metadata` as UTF-8, filtered to the three `DESKTOP_TARGETS` of `tools/check_deps.py`): `sentinel-host`'s normal dependency closure contains **zero** `tauri`, `axum`, `aws-lc-rs`, or `webpki-roots`, and `chrono` has only `arrow-*` / `parquet` reverse dependencies.
  - `crates/sentinel-core/Cargo.toml` is byte-identical to `origin/main` (zero new dependencies added for `src/shp1.rs`), and root `Cargo.toml` adds only `"crates/sentinel-host"` to `[workspace].members` (kept out of `[workspace.dependencies]`). Zero other workspace crates depend on `sentinel-host`.
- [ ] **Shared `SHP1` Codec, OS Local IPC & Mutual Auth:**
  - `cargo test -p sentinel-core shp1::` passes golden 20-byte header fixtures (all 7 `FrameKind`s including `HostEvent` and `SHP1_FLAG_BINARY_SECRET`), binary-secret frame round-trips, and rejects `BookSnapshot` frames with `bids.len() + asks.len() > 1_000` (Rule S3).
  - Integration tests exercise real OS transport (Named Pipe with `first_pipe_instance(true)` + `reject_remote_clients(true)` on Windows; Unix Domain Socket with verified `0600` perms inside `0700` dir, safe `MetadataExt::uid()` owner check, and `sun_path <= 100`-byte fallback on Unix).
  - On Windows, `--mode daemon` exits with code `2` and typed `HostError::UnsupportedMode`; in `--mode supervised`, omitting `--ipc-endpoint` exits with code `2`.
  - Mutual HMAC-SHA256 handshake (`hmac 0.13` + `sha2 0.11.3` + `subtle`) succeeds with valid `K_desktop` / `K_squant`; fails closed on wrong token, tampered `host_mac`, tampered `client_mac`, unknown role, or handshake > 5 s.
  - Malformed `SHP1` magic, unsupported version, invalid flags, plain-JSON `vault.unlock`/`vault.put_secret`, or oversized `payload_len` immediately closes the connection and increments `ipc_protocol_errors`.
- [ ] **RBAC Isolation (`ClientRole::Squant` vs `ClientRole::Desktop`):**
  - A client authenticated with `K_squant` succeeds on `health.ping`, `llm.list_profiles`, `llm.plan`, `llm.stream`, `llm.complete_structured`, and `llm.cancel` (own requests only).
  - The same `K_squant` client receives `FORBIDDEN_ROLE` on `vault.unlock`, `vault.lock`, `vault.put_secret`, `vault.delete_secret`, `vault.list_metadata`, `datahub.subscribe`, `provider.trigger_sync`, `identity.resolve`, `llm.update_config`, and `host.shutdown`.
- [ ] **Single `SPEC-0006` Producer Seam & Cross-Restart Sequence Continuity (NO Second Path):**
  - End-to-end offline test connects `HostIngestPublisher` over `SHP1` into a broker double enforcing `SPEC-0006` §4.2.1's `sequence > last_accepted` rule and `MarketTickEnvelope::validate()`, proving all canonical `DataHubTopic` families arrive validated with strictly monotonic host-restamped sequences.
  - **Kill/Restart Sequence Continuity Test:** test emits envelopes on `(provider, topic)`, kills `sentinel-host`, restarts `sentinel-host` against the same `data_root`, replays active `datahub.subscribe` requests, and asserts the **very first post-restart envelope is ACCEPTED** by the `SPEC-0006` broker double with **zero** `dropped_out_of_order` drops.
  - Raw vendor topics (e.g. `market:quote:AAPL`), payload/topic mismatches, `DataHubTopic::ProviderHealth` `MarketTickEnvelope`s, and non-monotonic upstream connector sequences are rejected before emission.
  - Under simulated consumer backpressure, `MarketQuote` topics drop superseded quotes via the keyed per-topic latest slot without dropping other topics, while book topics emit a synthesized `Status(Resyncing)` + `Stale` envelope stamped from the **same** monotonic per-`(provider, topic)` counter (never colliding with producer sequences, bounded memory).
  - Demand forwarding test proves `0 → 1` activates the connector and `1 → 0` deactivates it only after `unsubscribe_linger_ms` (and re-subscribe during linger cancels teardown).
  - **Snapshot requests (A1):**
    - A book ingest-queue overflow that synthesizes `Status(Resyncing)` also delivers exactly one snapshot request to the owning connector.
    - N `datahub.request_snapshot` calls on one topic inside one window yield one request to the connector, and a call made inside the window that follows a forwarded request is forwarded once that window ends (paused clock), with no further call.
    - `datahub.request_snapshot` from a `Squant` client returns `FORBIDDEN_ROLE`, and a non-book topic returns an error without reaching a connector.
    - End to end, once host and the `SPEC-0006` desktop host-bridge follow-up exist: with the desktop replay cache overflowed and no snapshot of that book in the previous 1 s, a second panel on a live, synced book topic receives a `BookSnapshot` within one rate-limit window (1 s; the `SPEC-0007` connector answers at its next 250 ms housekeeping tick).
- [ ] **Single-Writer Parquet Persistence & `SPEC-0025` Rosetta Stone Integration:**
  - Offline TET sync test persists raw OHLCV (with `SA-7` `OhlcvProvenance`), corporate actions, and macro vintages via `ParquetWriter` (`SA-9`, never opening DuckDB) while a concurrent `AnalyticalReader` (`SA-1`) scans the same `parquet_root` with zero lock errors, records job status via `StateStore::put_ingestion_job`, and pushes a compact `FrameKind::HostEvent(HostEvent::DataReady { .. })` frame (zero >1,000-row JSON payloads, zero `ProviderHealth` DataHub envelopes).
  - `identity.resolve` test proves `IdentityLookup` → `IdentityResolution` round-trip over `SHP1`; when `sentinel_has_rosetta` is active, tests prove `register_rosetta_providers` + `RosettaConfig` key injection + `RosettaService::open` + `maintenance_tick` bounded to `<= 1 tick / 10 s` and `budget_jobs <= 1_000` + `service.index()` passed to `transform_data` + `resolve_vendor_batch` pre-publish normalization (and `ingest_listing_history` / `link_entity_identifiers` hooks); when `not(sentinel_has_rosetta)`, `CanonicalPassthroughResolver` resolves canonical FIGIs and returns `NotFound` for unknown vendor tickers without fabricating a FIGI.
  - **Rosetta re-key test (rebuild-and-swap, `sentinel_has_rosetta`, scripted OpenFIGI transport, `tokio::time::pause()`, `VaultHost` wrapped with a `get_secret_internal` call counter):** (a) after boot (vault locked), OpenFIGI requests carry no `X-OPENFIGI-APIKEY` header, hold ≤ 10 jobs, and run at the keyless `25 req / 60 s` profile; (b) after `vault.unlock` + `vault.put_secret("openfigi", "api_key", ..)`, requests carry the header, hold ≤ 100 jobs, and run at the keyed `25 req / 6 s` profile (exactly 25 requests admitted in the first 6 s window and the 26th only after it); (c) after `vault.lock`, requests revert to keyless (no header, ≤ 10 jobs, `25 req / 60 s`) and the key-read counter records **zero** `get_secret_internal` calls during that rebuild; (d) a `resolve_vendor_batch` call in flight at each swap completes successfully on the old instance, and the same `RosettaResolverHandle` held by a connector resolves against the new index after each swap; (e) exactly one maintenance task is alive after each swap, and no two instances write to SQLite concurrently.
- [ ] **BYOK Vault Ownership & `SPEC-0012` Gap G1 Closure:**
  - `VaultHost` unlocks via binary-secret `vault.unlock`, stores/lists metadata (`VaultMetadataDto.updated_at` mapped from `SecretMetadata.updated_at`)/deletes secrets, and on `vault.lock` blocks new lookups and drains in-flight borrows so the master key zeroizes deterministically; subsequent BYOK LLM calls skip cloud targets with `MissingCredential` while `Loopback` local models remain callable.
  - Missing BYOK key or locked vault on a BYOK provider emits `FrameKind::HostEvent(HostEvent::ProviderHealthChanged { state: MissingCredential | VaultLocked, .. })` without tight-loop retries.
  - `VaultCredentialSource` fetches keys per call using `SPEC-0012` A1 `"llm_*"` provider IDs (rotating a key takes effect on the next `ScriptedLlmTransport` call); `llm.update_config` atomically rebuilds `Arc<LlmGateway>` while in-flight streams finish cleanly.
  - With `EgressPolicy` denying `PrivateDocument` to cloud, `LlmService` returns `NoEligibleRoute` / `EgressDenied` with **zero** vault lookups and **zero** transport calls.
  - Host daily budget cap (`llm_squant_daily_budget_micro_usd`) rejects excess `Squant` calls pre-flight with `BudgetExceeded` and zero transport calls, tags `LlmCallRecord.tag` with `"role:squant|..."`, and **preserves accumulated daily spend across a host restart** under the JSONL fallback.
  - `HostUsageSink` persists an audit record for every call and fails closed (`AUDIT_BACKPRESSURE`) when the bounded channel is saturated.
- [ ] **Secret Redaction & Zero Leaks (Rule S5):**
  - Full integration run with `tracing-subscriber` capturing all log levels (`TRACE`–`ERROR`), every `SHP1` response/error/event frame, and every persisted `llm_audit` record contains **zero** occurrences of planted canary values (`CANARY-VAULT-PASS-99`, `CANARY-API-KEY-88`, `CANARY-SESSION-TOK-77`, `canary-sec-contact@example.invalid`, `CANARY-FINNHUB-QS-66`).
  - `sentinel-host serve` on Unix rejects `--auth-token-file` with world/group-readable permissions (exit code `2`) and accepts zero secrets via CLI flags or environment variables.
- [ ] **Lifecycle, Heartbeat & Graceful Shutdown:**
  - `FrameKind::Heartbeat` arrives on schedule (`heartbeat_interval_ms`) under `tokio::time::pause()` with valid `rss_mb` and `provider_states`, and `FrameKind::HostEvent` pushes arrive on provider health changes and `DataReady` completions.
  - Closing `stdin` in `--mode supervised` (via the dedicated `std::thread` EOF watchdog) AND sending `host.shutdown` while `stdin` remains open both trigger clean graceful shutdown within `< 5 s` (no Windows `stdin` hang!), flushing open recorder/audit buffers, unlinking any Unix socket, and exiting `0`.
  - `HOST_SRC_HYGIENE_OK` passes: zero `unsafe` blocks, zero `.unwrap()`, `.expect()`, `println!`, `eprintln!`, `dbg!`, `TcpListener`/`TcpStream`, or locks held across `.await` in `crates/sentinel-host/src/**` and `crates/sentinel-core/src/shp1.rs`.
- [ ] **Budgets & Clean Hygiene:**
  - §5 Criterion benchmarks compile and measured latency/throughput values plus the `ram_budget` (`memory-stats`) idle/active RSS measurements satisfy every absolute ceiling in §5 (recording the initial baseline in `.sentinel/handoff.json`).
  - Full test suite passes under the blackhole proxy (`HTTP_PROXY`/`HTTPS_PROXY=http://127.0.0.1:9`) with zero live network calls.
  - All commands in Section 6 exit with code `0` and literal outputs are recorded in `.sentinel/handoff.json`.
  - `git diff --name-only origin/main...HEAD` contains zero files outside Section 2 (`Scope & Ownership Boundary`), and zero unrelated auto-formatter churn.

---

## Open Questions / ADR Decisions for Human Sign-Off (defaults applied until answered)

- **Q1 — Closed Workspace Map ADR (`/AGENTS.md` §2):** Placing the composition host binary at `crates/sentinel-host/` mirrors `crates/sentinel-mcp/` (`SPEC-0014`) rather than introducing a second top-level `apps/host/` directory. *Recommendation:* approve `crates/sentinel-host/` in `/AGENTS.md` §2.
- **Q2 — `ProviderId` vs `SPEC-0012` Vault Key Prefix (§4.8 item 2):** `ProviderId` currently rejects dots (`.`), while `SPEC-0012` uses `"llm.anthropic"`. *Recommendation:* amend `SPEC-0012` manifests & §4.4 to `"llm_anthropic"` / `"llm_openai"` / `"llm_gemini"` / `"llm_vertex_gemini"` / `"llm_openrouter"` so `sentinel_core::ProviderId` stays unchanged.
- **Q3 — Windows Named Pipe DACL Hardening under `unsafe_code = "deny"`:** On Windows, `tokio::net::windows::named_pipe::ServerOptions` exposes `first_pipe_instance(true)` and `reject_remote_clients(true)` safely, while custom Win32 `SECURITY_ATTRIBUTES` DACL binding is `unsafe`. *Decision applied for v1:* ship v1 100% safe using `--mode supervised` only on Windows + `first_pipe_instance(true)` + `reject_remote_clients(true)` + mandatory 256-bit mutual HMAC-SHA256 handshake; revisit Windows daemon mode / owner-only DACL only if a small audited safe wrapper crate is approved in `deny.toml`.
- **Q4 — Default Host Daily LLM Spend Ceilings:** Proposed defaults are `$25.00/day` host-wide and `$5.00/day` for `ClientRole::Squant` (`sq.ai`), user-configurable in `host.toml` and persisted across restarts. *Recommendation:* accept.
