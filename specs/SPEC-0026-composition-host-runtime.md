# SPEC-0026: Composition Host Runtime — Out-of-Process Provider/DataHub Bridge, BYOK Vault Injection & Authenticated Local LLM Gateway IPC

- **Spec ID:** `SPEC-0026`
- **Status:** `Draft` *(Fix Round 1 — PR #6 review findings & Tech Lead binding decisions applied; Amendment A1 — owner-approved "base wanted" transport, 2026-12-08, applied in place; A1.1 — owner-approved pre-wire slice of A1, 2026-12-08/09, the only part of this Spec exempt from the §2 Pre-Flight Gate; Amendment A2 — owner-approved M1/M2 milestone split, 2026-12-09, §0, which replaces the §2 gate for M1)*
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
>   - *Verbatim-names rule.* Every name that §4.3, §4.3.2, §4.3.3 or §4.3.4 defines is copied exactly: identifiers, variants, serde strings, op names and error codes. Where the slice needs a name the Spec does not define, it uses the slice-local name from the table below and says so in the item's doc comment ("slice-local name, SPEC-0026 A1.1"). It invents nothing else. **SPEC-0026 M1 completes the `SHP1` codec in this same file around these items. It does not rename, re-shape or remove any of them.** The module doc comment of `shp1.rs` says: "Items here are owned by the SPEC-0026 A1.1 pre-wire slice; SPEC-0026 M1 completes the SHP1 codec in this file around them, unchanged."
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

> **Amendment A3 (2026-12-09, Tech Lead relaying owner direction — SEC contact validation, `INVALID_CREDENTIAL`; PR #135 fix round 1):** the owner wants a practical app, so the better behaviour of PR #135 is kept and recorded here. Numbering: A1, A1.1 and A2 are taken, so this is A3.
> - **Sync-time check (§0.5.5 vertical-slice-2 note, "Order", credentials step).** A present `sec_edgar / user_agent` entry that fails `validate_sec_user_agent` is refused with the new code `INVALID_CREDENTIAL` plus a short static reason (for example "contact email is a placeholder"), not `MISSING_CREDENTIAL`. `MISSING_CREDENTIAL` stays for an absent entry. The check still runs before any request, so no SEC call is made. The reason never echoes the stored value (S5).
> - **Code list.** `INVALID_CREDENTIAL` (`sentinel_core::shp1::INVALID_CREDENTIAL`) joins the §0.5.5 error-code vocabulary, and `vault.put_secret` for `sec_edgar / user_agent` answers it too, so KEYS refuses a bad contact on save.
> - **Desktop pass-through.** SPEC-0006 Amendment A8 owns the desktop mapping (the new `IpcError::CredentialRejected` and the bounded message).
> - **Test.** `missing_or_invalid_sec_contact_is_refused_before_any_request` (`crates/sentinel-host/tests/fundamentals.rs`) covers the absent case (`MISSING_CREDENTIAL`, zero requests); the present-but-invalid case (`INVALID_CREDENTIAL`, zero requests) lives in `invalid_sec_contact_is_refused_when_saved_with_the_exact_reason` and `stored_invalid_sec_contact_is_refused_at_sync_with_the_reason`.

## 0. Amendment A2 — Milestone Split: M1 "Real OHLCV on Demand" and M2 (APPROVED, owner, 2026-12-09)

> **Status: APPROVED (owner, 2026-12-09).** This section was drafted as Proposed Amendment PA-2. At sign-off it took the next free amendment number of this Spec, **A2**. A1 is the PA-1 "base wanted" transport (merged in PR #69), and its pre-wire slice A1.1 (PRs #74 and #75) is a sub-item that took no number. Every "PA-2" in other Specs and in `docs/adr/ADR-0001` now reads "SPEC-0026 A2"; question labels `PA2-Qn` and cross-spec ids `X-26-PA2-n` keep their names.
>
> **Sign-off pointers (applied).**
> - The §2 Pre-Flight Gate now points to §0.3, which replaces it for M1.0, M1.1 and M1-R.
> - §7 now points to §0.7, which is the acceptance list for M1.
> - M2 keeps §2 and §7 as written.
>
> The only other in-place body change is an erratum, not part of A2: the stale self-test count "31–34 / 34 cases" in §1, §2, §4.1 and §7 becomes `N+4` (33 + 4 = 37 at `441e81f`), and that applies to M2 as well.
>
> **Errata from issue #90 (2026-12-09, Architect; corrected in place; no amendment number and no new milestone).** These were found in the final verification of PR #68. The first item was a must-fix before M1.1 branches.
> - **Quota reset (must-fix).** `quota.reset_provider` is accepted only while that provider's ledger is fail-closed. It clears only that state and restarts the ledger with every current period charged at its full limit, so a reset never hands back quota. It is refused with the new code `QUOTA_RESET_REFUSED` on a healthy ledger. The fail-closed state now lasts until a reset, and the file is left untouched. The once-per-UTC-day limit is removed, because the precondition bounds the reset. The reset is audited with a `resets` entry, a redacted log line and one `ProviderHealthChanged`. The changes are in §0.5.3 (op row), §0.5.5 ("Missing or corrupt file at boot", "Clock corrections", "Supported reset") and §0.7 ("Fail closed at boot", "Reset only while fail-closed", "Two resets cannot exceed a plan"). The issue's Tiingo test wording (monthly set) and live-reservation items are settled by the same text.
> - **History floor.** `s` and `e` are per job, `e` counts returned bars, a floor is recorded only by a completed job, and the zero-bar re-probe cost is stated (§0.5.5 "What is recorded", §0.7).
> - **Weekday shift.** The D3 argument of §0.5.6 step 1 now says that a shift onto an earlier weekday is caught only by producer dating.
> - **W1 rule 4.** Host writer tests live under `crates/sentinel-host/tests/` (§0.7 "W1 gate").
>
> **Dependency on sign-off (satisfied 2026-12-09).** A2 and ADR-0001 are both approved, so the dependent milestones of SPEC-0006 A4 (SPEC-0006 A4.1 to A4.5) are no longer blocked on sign-off. Their technical pre-flights still apply.
>
> **Date and author:** 2026-12-08, Architect. Audited against `main` @ `441e81f`.
>
> **Cross-references:** ADR-0001 (`docs/adr/ADR-0001-sentinel-host-crate.md`, ACCEPTED by the owner 2026-12-09); SPEC-0003 Amendment A3 (SA-1, SA-7, SA-9); SPEC-0006 Amendment A4 (desktop host bridge and the brapi stamp fix F-BR); SPEC-0027 Amendments A2 (shared state lock, storage carve-out) and A3 (desktop profile wiring).

### 0.1 Why split

- **Nothing writes OHLCV in production.** `write_raw_ohlcv_parquet` has no production caller. Its only callers are `crates/sentinel-storage/tests/analytical.rs`, `crates/sentinel-storage/benches/storage_bench.rs` and `apps/desktop/src-tauri/tests/common/app.rs`. Gap G1 (this Spec) is meant to be that writer.
- **The §2 Pre-Flight Gate is one indivisible hard stop.** Several of its items do not exist yet:
  - `SPEC-0012` is still `drafting` in `docs/ledger.json`, so item 2 cannot pass.
  - `/AGENTS.md` §2 has no `crates/sentinel-host/` entry, and `crates/sentinel-host/AGENTS.md` does not exist (item 1).
  - SA-1, SA-7 and SA-9 had no owning text before SPEC-0003 A3 (item 3).
- **Most of this Spec is not needed for a chart.** A typed ticker becomes a real chart through the host's on-demand OHLCV path alone: §4.2, §4.3, the minimal vault of §4.5.1, §4.4.2 identity, §4.4.3 persistence and §4.6. The LLM service (§4.5.2), live streaming and the recorder do not take part.

### 0.2 Milestones

| Milestone | Delivers | Depends on SPEC-0012? |
| --- | --- | --- |
| **M1 — real OHLCV on demand** | The completion of `sentinel_core::shp1` (§4.3.3) in the file A1.1 created, around A1.1's pre-wired items (§0.5.1); host lifecycle (§4.2, §4.6), the `SHP1` server with mutual auth and RBAC (§4.3), demand-driven daily OHLCV ingestion from the merged connectors (brapi, B3 COTAHIST, EODHD, Tiingo) with BYOK keys from the vault, Parquet persistence through the single writer (SA-9), a minimal `VaultHost`, identity through `CanonicalPassthroughResolver` (and through SPEC-0025 when it is compiled in, see M1-R), the `check_deps.py` row and the root member line | **No** |
| **M1-R — Rosetta wiring** | The `#[cfg(sentinel_has_rosetta)]` path of §4.4.2: all seven SPEC-0025 CS-5 obligations, `RosettaHost`, and rebuild-and-swap re-keying. **If SPEC-0025 is on `main` when M1 branches, M1-R is part of M1**, and M1 runs every §4.4.2 Rosetta test. Otherwise it is a follow-up PR on `feat/spec-0026-m1r-rosetta` that must merge before the end-to-end chart gate (§0.9) | No |
| **M2 — the rest** | §4.5 LLM (`VaultCredentialSource`, `LlmService`, budgets, audit, SA-10, `SPEC-0018` alignment), live envelope forwarding (§4.4.1 `HostIngestPublisher`, sequence re-stamping, backpressure, `DemandTracker` for live topics), the SPEC-0007 streaming connectors and recorder, wiring Amendment A1's `datahub.request_snapshot` to the live host. Its `DataHubRequestSnapshotDto` (with `validate`), `authorize_request_snapshot`, `ClientRole`/`FORBIDDEN_ROLE`, `SNAPSHOT_REQUEST_MIN_INTERVAL` and the host-side `SnapshotRequestGate`/`SnapshotRequestDecision` already exist in `shp1.rs` from A1.1, so M2 only connects them to the orchestrator. The gate stays on the host side, where it limits both desktop requests and the host's own overflow requests. The desktop's real `BaseRequestSink`, plugged into the SPEC-0006 A6.1 pump, is SPEC-0006 A4.5), `--mode daemon` and `ClientRole::Admin`, macro, filings and corporate-action sync datasets, and every §5 budget that M1 does not measure | **Yes** (unchanged: SPEC-0012 + A1 key naming) |

The SPEC-0012 hard dependency is dropped **for M1 and M1-R only**. M2 keeps the full §2 gate as written.

**M1 lands as two PRs, so the host and the desktop bridge can be built in parallel:**
- **M1.0 — codec completion.** Only `crates/sentinel-core/src/shp1.rs` and its unit tests and golden fixtures (§0.5.1). It creates no crate and touches no manifest, so it needed only the A2 sign-off, not ADR-0001; both are approved (2026-12-09). **A1.1 merged on `main` is a merge gate for M1.0**, not a branch gate. It has been satisfied since PR #75 merged.
- **M1.1 — the host.** Everything else in M1, under the full §0.3 gate.

SPEC-0006 A4.1 (the desktop supervisor and client) branches as soon as M1.0 and SPEC-0027 (with its A2 and A3) are merged.

### 0.3 M1 Pre-Flight Gate (replaces the §2 gate for M1 only; hard stop)

Before writing code, the implementer verifies on `main` that:

1. **Governance (M1.1 only).** ADR-0001 is `ACCEPTED`, `/AGENTS.md` §2 carries its `crates/sentinel-host/` line, and `crates/sentinel-host/AGENTS.md` exists with the ADR-0001 §3.2 text.
2. **Merged Specs.** `SPEC-0011` and `SPEC-0006` (with A3, F-D3) are merged. Both already are.
3. **Codec base (M1.1).** M1.0 is merged, and through its merge gate A1.1 is too. M1.0 itself only needs A1.1 merged before it merges (§0.2).
4. **Storage seams.** SPEC-0003 Amendment A3 milestone **A3.1** is merged: SA-7 `OhlcvProvenance`, SA-9 `ParquetWriter`, the duplicate-label guard, the read-side dedup and `StateStore::fail_unfinished_ingestion_jobs`. A3.2 (SA-1 `AnalyticalReader`) is **not** required for M1.

5. **SPEC-0027 is merged together with its Amendments A2 and A3: a branch gate for M1.1.** M1.1 cannot compile without SPEC-0027's APIs: `StorageProfile`, `StorageConfig::for_profile`, `verify_isolation`, the shared state lock, and the isolation line in `ParquetWriter::from_config`. Stacking M1.1 on an unmerged SPEC-0027 branch is allowed only with the TECHLEAD's explicit agreement, and the M1.1 PR then merges strictly after SPEC-0027.

   A2 makes the `state.sqlite3` lock shared, so the host and the desktop can both open `StateStore`; with the original exclusive lock, whichever opens second fails with `StoreBusy`. A3 resolves the same profile and data root in the desktop that the host receives. Without SPEC-0027, a debug host would write real vendor data into the production folder: the PersonalBB incident class.

One more item is a **merge gate** (M1.1 may branch and be reviewed before it lands, but merges only after it; M1.0 is not affected):

6. **SPEC-0006 A4 milestone F-BR (X-06-A3-1) is merged.** Until it lands, brapi stamps daily bars at the vendor epoch (`13:00Z` or `03:00Z`, `crates/sentinel-providers/src/brapi/mod.rs:611`). `bar_known_at_ns` rejects such a daily label, and M1 fails the job with `PRODUCER_STAMP` (§0.5.6), so no brapi daily bar could ever be stored.

`SPEC-0012`, `SPEC-0025` (see M1-R), SA-1, SA-10, `SPEC-0007` and Amendment A1 beyond its A1.1 slice are **not** M1 pre-flight items. **M1.1 runs the `HOST_TREE_CLEAN_OK` graph query of §6 as its first commit**, right after creating `crates/sentinel-host/Cargo.toml` (ADR-0001 is accepted by then), and records the result in the handoff. If `aws-lc-rs` or `webpki-roots` reach the host only through the build-only DuckDB download edge (`libduckdb-sys -build-> ureq`), the gate adopts the `BUILD_ONLY_EXEMPT_EDGES` rule of `tools/check_deps.py` for that edge alone. It is never weakened in any other way. If a hard item fails, stop and report `BLOCKED: pre-flight`.

### 0.4 M1 Scope & Ownership Boundary (closed)

M1 uses the §2 Authorized Paths, with these restrictions:
- `crates/sentinel-host/Cargo.toml` declares exactly the internal crates `sentinel-core`, `sentinel-storage` and `sentinel-providers`. **No `sentinel-llm`** in M1; M2 adds it. The `check_deps.py` row of §4.1 is unchanged, because an allowed edge is a ceiling, not a requirement.
- `crates/sentinel-host/build.rs` probes only `sentinel_has_global` and `sentinel_has_rosetta`. `sentinel_has_stream` arrives with M2.
- `crates/sentinel-host/benches/**` holds only the M1 benches of §0.8.
- `crates/sentinel-core/src/shp1.rs` (already created by A1.1; M1 adds to it and never changes an A1.1 item; the `pub mod shp1;` line already exists), the root `Cargo.toml` member line, `tools/check_deps.py` (row + the four host cases of §4.1, appended after the existing cases: 34–37 on `main` @ `441e81f`) and the `Cargo.lock` sync are as in §2.

Everything else in §2 "Protected" stays protected. In particular, `apps/desktop/**` belongs to SPEC-0006 A4, `crates/sentinel-storage/**` to SPEC-0003 A3 and SPEC-0027, and `crates/sentinel-providers/**` to its owners. M1 builds connectors only through their public constructors and never edits a provider file.

### 0.5 M1 Contracts (deltas against the body; everything not named here is as written in §4)

#### 0.5.1 Wire codec (`sentinel_core::shp1`): frozen once, in M1
- **A1.1 comes first.** SPEC-0026 A1.1 (text PR #74 and code PR #75, both merged; owner approval 2026-12-08/09, recorded in `docs/ledger.json`) waives the pre-flight only for `crates/sentinel-core/src/shp1.rs` and its `pub mod shp1;` line. **Its text defines these items, not this section.** It creates:
  - `ClientRole` (`Desktop`, `Squant`, `Admin`) and `FORBIDDEN_ROLE`;
  - `DataHubRequestSnapshotDto` and its `validate`;
  - `authorize_request_snapshot`;
  - `SNAPSHOT_REQUEST_MIN_INTERVAL`;
  - `SnapshotRequestGate` and `SnapshotRequestDecision`, the pure std-only host-side per-topic gate.

  The desktop half of the slice is SPEC-0006 A6.1 (the base-request pump), not A1.1.
- **M1.0 completes the §4.3.3 codec in that existing file, around those items and without changing them.** The completion is the 20-byte header, all seven `FrameKind`s, the binary-secret framing, the handshake messages and every other DTO.
- **The M1 golden fixtures cover the A1.1 items too:** one control-frame fixture for `DataHubRequestSnapshotDto`, and the exact role strings of `ClientRole`.
- Later milestones add ops and DTO variants but never change the header, a frame kind or an existing field or name.
- Two additive DTOs, owned by this Spec:
  - `HostEvent::JobFailed { job_id: String, provider_id: Option<String>, dataset: String, code: String, observed_at: String }`. `code` is one of the §0.5.6 job codes. It never carries vendor text, a path, a URL or a secret.
  - The `provider.trigger_sync` payloads of §0.5.5.

#### 0.5.2 Process, CLI and storage profile
- **Supervised mode only in M1** (all platforms). `--mode daemon` returns exit `2` with `HostError::UnsupportedMode("daemon mode arrives in SPEC-0026 M2")`; on Windows the §4.2 message stays.
- **New mandatory flag `--profile prod|dev|test`** in `serve`. The host builds `StorageConfig::for_profile(profile, data_root)` (SPEC-0027 §4.1) and calls `verify_isolation()` before it touches the disk: no `create_dir_all`, lock, temp file or connection before it. A refusal exits `2` with the storage message, and no file is created.
- **One host per data root.** Right after `verify_isolation`, and before `StateStore::open`, `ParquetWriter::from_config` or any vault work, the host creates `<data_root>/host/` if needed and takes an exclusive, no-wait `File::try_lock` on `<data_root>/host/host.lock`. It holds the lock for its whole life.
  - If the lock is held, the host exits with the dedicated code **`3`** (`host_already_running`) and touches nothing else. Exit `3` means "retry later" (for example, an orphan host still shutting down after a desktop crash). Exit `2` stays reserved for configuration and profile refusals, which retrying cannot fix.
  - Single-flight, the no-overlap rule, the quota ledger and the one-unlocked-vault rule are therefore never shared between two host processes. The supervisor passes exactly the profile and data root the desktop resolved (SPEC-0027 A3; SPEC-0006 A4 §A4.1.2). Passing `--profile` is not a secret and may be logged.
- **Boot sequence (M1):** §4.6.1 item 1 without `LlmService`, the recorder, the Rosetta maintenance task (added by M1-R) and the `boot_epoch_ms` step. `boot_epoch_ms` serves only live envelope sequencing, so it arrives with M2, and M1 never renames a file over an existing **analytical** file. Host state files (quota ledger, history floor) are replaced by rename under the rules of §0.5.5. M1 adds `ParquetWriter::from_config(&config).await?` (SA-9; never `ParquetWriter::new`, so the storage-side isolation check also applies). `StateStore::open` takes the **shared** state lock (SPEC-0027 A2).
- **`HostConfig` (M1 fields):** `shutdown_grace_ms`, `max_concurrent_connections` and the `rosetta_*` fields are as in §4.2. `heartbeat_interval_ms` keeps its default of `5_000`, but its M1 range is `1_000..=5_000`, so the desktop's fixed 15 s silence cutoff (SPEC-0006 A4.1.3) is always at least 3 intervals. New in M1:
  - `ohlcv_sync_cooldown_ms: u32`, default `900_000` (15 min), range `0..=86_400_000`;
  - `ohlcv_max_concurrent_jobs: u8`, default `2`, range `1..=8`;
  - `ohlcv_job_queue_capacity: u16`, default `32`, range `1..=256`;
  - `ohlcv_default_history_years: u8`, default `5`, range `1..=20`;
  - `ohlcv_force_min_interval_ms: u32`, default `60_000`, range `10_000..=3_600_000`;
  - `ohlcv_forced_jobs_per_hour: u16`, default `20`, range `1..=200`;
  - `ohlcv_upstream_cooldown_ms: u32`, default `60_000`, range `10_000..=3_600_000`;
  - `ohlcv_history_floor_ttl_ms: u64`, default `604_800_000` (7 days), range `3_600_000..=2_592_000_000`.

  The `llm_*`, `recorder_enabled`, `ingest_queue_capacity`, `unsubscribe_linger_ms`, `sec_edgar_user_agent`, `routing_config_path` and `user_llm_*` fields arrive with M2. `deny_unknown_fields` stays, so an M1 binary refuses an M2 config file (exit `2`), never ignores it.

#### 0.5.3 Operations served in M1 (§4.3.4 subset)

| Op | Roles | M1 behaviour |
| --- | --- | --- |
| `health.ping` | Desktop, Squant | As §4.3.4 (`active_llm_streams = 0`, `active_subscriptions = 0`) |
| `provider.trigger_sync` | Desktop | §0.5.5, dataset `ohlcv_daily`; dataset `fundamentals` per the note below (vertical slice 2); any other dataset → `INVALID_ARGUMENT` |
| `provider.list_status` | Desktop | As §4.3.4 |
| `provider.set_enabled` **(new)** | Desktop | `{ provider_id, enabled }`. **M1 allow-list: `b3_cotahist` only**, the one `opt_in_download` provider with an M1 route. Every other provider (including `kalshi`, which owner decision #45 forbids storing) → `INVALID_ARGUMENT` and no write. For `b3_cotahist`, `true` writes `StateStore::put_provider_entitlement(id, "fetch_opt_in", true)` and calls `ProviderRegistry::grant_opt_in(OptInGrant { provider, granted_at: now })`; `false` writes `false` and calls `revoke_opt_in`. At boot, the host replays into `grant_opt_in` only the `fetch_opt_in = true` rows whose `provider_id` is on the same allow-list, before it accepts connections. Any other row is ignored and counted, with one redacted log line naming the provider id. A unit test asserts `ProviderRegistry::fetch_mode(b3_cotahist) == OptInDownload` |
| `identity.resolve` | Desktop | As §4.3.4, through the active resolver (§0.5.4) |
| `vault.unlock`, `vault.lock`, `vault.put_secret`, `vault.delete_secret`, `vault.list_metadata` | Desktop | As §4.3.4 and §4.5.1, minimal `VaultHost` (§0.5.7) |
| `host.shutdown` | Desktop | As §4.6.1 |
| `quota.reset_provider` **(new)** | Desktop | `{ provider_id }`: the supported recovery of a **fail-closed** ledger (§0.5.5, "Supported reset"). It clears only the fail-closed state and never lowers a count. On a healthy ledger it is refused with `QUOTA_RESET_REFUSED` and changes nothing |
| `datahub.subscribe`, `datahub.unsubscribe`, `datahub.request_snapshot` (A1), `llm.*` | as §4.3.4 and A1 | `FrameKind::Error { code: "NOT_AVAILABLE" }` with no side effect, after the role check (so `Squant` still gets `FORBIDDEN_ROLE` on `datahub.*`). M2 serves them |

`ClientRole::Admin` is refused at the handshake in M1 (it is daemon-only).

> **Note (vertical slice 2, 2026-12-09, owner-approved brief §2/§7; PR `feat/fundamentals-us-host`):** `provider.trigger_sync` also accepts `dataset = "fundamentals"` (`sentinel_core::shp1::DATASET_FUNDAMENTALS`). No new op, frame or flag; `DataReady` / `JobFailed` carry `dataset: "fundamentals"` and `provider_id: "sec_edgar"`.
> - **Validation.** `start` and `end` must be `None` (else `INVALID_ARGUMENT`); every other §0.5.5 step-1 check applies.
> - **Order.** Route (`Route::for_token` market: US → SEC EDGAR; B3 → `NO_ROUTE` until the CVM PR) → credentials: the vault entry `sec_edgar / user_agent` (the user's SEC contact, `"<AppName> <email>"`, entered in KEYS; no default) must exist and pass `validate_sec_user_agent`, else `MISSING_CREDENTIAL` when the entry is absent or `INVALID_CREDENTIAL` when it exists but fails `validate_sec_user_agent` (Amendment A3; `VAULT_LOCKED` when locked); `force` follows the §0.5.5 force bounds → identity (`check_listing`) → failure cooldowns (`IDENTITY_MISMATCH` / `PRODUCER_*`: `ohlcv_sync_cooldown_ms`; `UPSTREAM` / `RATE_LIMITED`: `ohlcv_upstream_cooldown_ms`) → freshness cooldown `fundamentals_sync_cooldown_ms` (new `host.toml` key, default 6 h, range `0..=604_800_000`; `Fresh` with an empty job id, bypassed by `force`) → single flight per FIGI (`Joined`) → queue (`BUSY` above `ohlcv_job_queue_capacity`). One fundamentals job runs at a time host-wide. No quota ledger: SEC has no quota; its fair-access cap (≤ 10 req/s, burst 1) is one `SecLimiter` shared by every job of the process.
> - **Job (Rules D1, D3).** SEC `company_tickers_exchange.json` must map the ticker to exactly one CIK on the token's exchanges (`US`: Nasdaq, NYSE, CBOE; `XNAS`: Nasdaq; `XNYS`/`ARCX`: NYSE), and that CIK's Submissions `tickers` must contain it; else `IDENTITY_MISMATCH` and nothing more is fetched or written. Submissions, then CompanyFacts, each parsed with `as_of` = its own `captured_at`, read from the host clock after the body is complete, so every stored fact has `known_at <= captured_at`. Publications are classified per accession (core `fundamentals::classify`, SPEC-0029 §4.3.3 cases 1–3; content hash over taxonomy, concept, unit, period, value and form, never `fy`/`fp`/`frame`). Writes go only through the single writer (`write_issuer_links` / `write_company_profiles` when changed, `write_fundamental_facts` for new publications); no row is ever rewritten. Persisted taxonomies: `us-gaap`, `ifrs-full`, `dei`.
> - **Rule S5.** The SEC contact is handled as an API key: read per job, never logged, never in an error, an event or any outbound frame; it leaves the host only as the `User-Agent` of SEC requests.

> **Note (vertical slice 3, 2026-12-09, owner-approved brief §2/§8/§9; PR `feat/macro-br-host`):** new op `provider.trigger_macro_sync` (`ControlOp::ProviderTriggerMacroSync`, **Desktop only**; Squant and Admin get `FORBIDDEN_ROLE`). The frozen codec's frames, header and flags are unchanged; the request is `MacroSyncReq { dataset: "macro_series" | "econ_calendar", region: "BR" | "US", force }` (`deny_unknown_fields`, exact values, else `INVALID_ARGUMENT`), the reply reuses `TriggerSyncResp`, and `DataReady` / `JobFailed` carry the dataset (`provider_id` `"bcb+ibge"` for BR series, `"ibge"` for the BR calendar).
> - **Order.** Validation → route (BR: BCB SGS/Olinda + IBGE SIDRA/calendar, keyless, on the raw host transport under each provider's registry limiter, breaker and fetch gate; US: `NO_ROUTE` until the FRED branch, brief PR4) → single flight per (dataset, region) (`Joined`; `force` never bypasses it) → freshness cooldown per (dataset, region) after a completed job (new `host.toml` keys `macro_series_cooldown_ms`, default 6 h, and `macro_calendar_cooldown_ms`, default 24 h, both `0..=604_800_000`; `Fresh` with an empty job id; bypassed by `force` only). One macro job runs at a time host-wide. No quota ledger (no vendor quota).
> - **Series job (Rule D3).** The region's whole closed catalog (`sentinel_core::macro_catalog`) plus the reference-pinned Focus annual ids `bcb.focus.anuais.<TOKEN>.<YYYY>` for `Y..Y+2` (observation date = survey date). Ingestion path only (`extract_raw` + `parse_payload`). Each capture is folded against the stored heads (`ParquetWriter::macro_heads`, `vintage::fold_capture`): an unchanged value and preliminary flag writes nothing; otherwise one appended row with `realtime_end = None` (append-only; `Close` deltas are dropped). IBGE prints captured within 35 days of their calendar release get `known_at` = the release instant and a `vintage_id` with the `-off-` infix; every other row gets the capture instant and `-cap-`. Every row has `known_at <= captured_at`, else the job fails `PRODUCER_STAMP`. One `write_macro_vintages` file per observation year per job, across series.
> - **Calendar job.** IBGE release calendar `today − 30 d .. today + 90 d`, SPEC-0031 §4.7.1 keys, `known_at` = the capture instant; a version is written only when `(event_id, content_sha256)` differs from the stored head (`econ_calendar_heads`); absence is never cancellation; a row whose printed time is untrusted (`time_trusted = false`) is stored date-only; a documented monthly product (the IPCA family of `IBGE_RELEASE_PRODUCTS`) without a stated reference end covers its start month, so `ECAL` can link it to its first print.
> - **Desktop.** `request_macro_sync({dataset, region, force})` (control, waits for the job like `request_ohlcv_sync`), `macro_catalog()` (control, JSON), and the binary Arrow commands `fetch_macro_vintages_arrow`, `fetch_macro_monitor_arrow`, `fetch_econ_calendar_arrow` (core `display_state` applied; adds `display_state`, `actual`, `actual_known_at`), each refusing a missing `asOfUtc`; `fetch_macro_pit_arrow` gains an optional `startDate`.
> - **Readers (§9 must-fix).** `query_macro_pit_arrow` (and the OHLCV × macro join) now reads a `realtime_end` later than `as_of` as NULL.

#### 0.5.4 Identity (Rule D1)
- **Resolver selection.** With `#[cfg(sentinel_has_rosetta)]` (M1-R), the host uses the §4.4.2 `RosettaHost` and `RosettaResolverHandle`. Without it, it uses `CanonicalPassthroughResolver`, which resolves an already-canonical FIGI, returns `Ok(None)` / `IdentityResolutionDto::NotFound` for every vendor symbol, and never fabricates a FIGI.
- **Test seam (binding).** The library's `HostRuntimeBuilder`, which already takes `llm_transport(...)` for tests (§4.5.2), gains three `#[doc(hidden)]` methods:
  - `identity(Arc<dyn HostIdentity>)`, where `HostIdentity` is the host-internal trait behind both resolvers and the listing check;
  - `http_transport(Arc<dyn Transport>)`, the SPEC-0004 transport for the scripted vendor fixtures;
  - `ohlcv_source(ProviderId, Arc<dyn OhlcvSource>)`, a test double that returns a fixed `ProviderOutput` with no producer-side guard.

  `src/main.rs` never calls any of them, which the §6 gate `HOST_NO_TEST_SEAM_IN_MAIN_OK` enforces (a grep of `src/main.rs` for `.identity(`, `.http_transport(`, `.ohlcv_source(` and `.llm_transport(`). Every positive §0.7 test runs through this seam with a `tests/common/FixtureIdentity`.
- **Listing check before any vendor call.** A sync request names a FIGI **and** the listing the user resolved it from: `ticker`, plus the `exchange` token the user typed, which `ResolvedIdentityDto.exchange` echoes. The host runs its `identity.resolve` handler in-process, with no IPC round trip:
  - with SPEC-0025 compiled in, it builds `sentinel_core::rosetta::IdentityLookup { symbol: ticker, namespace_hint: User { exchange: <token parsed by SPEC-0025 §4.1.4> }, asset_class: None, as_of: requested_at }`;
  - under passthrough, it uses the `shp1::IdentityLookupDto` mirror, and the result is `NotFound` for every ticker.

  The host proceeds only if the result is `Resolved` **and** its canonical FIGI equals the requested FIGI. Otherwise:
  - `NotFound`, `Ambiguous`, or `Resolved` to a different canonical FIGI → `IDENTITY_UNVERIFIED`;
  - `Unavailable` → `IDENTITY_UNAVAILABLE`.

  Either way the host makes zero transport requests. Under passthrough every request ends in `IDENTITY_UNVERIFIED`, so **M1 without M1-R cannot fetch a typed ticker.** This is intended: the end-to-end chart needs SPEC-0025 (§0.9).
- **A ticker must be a ticker.** If `ticker` parses as a `Figi`, `Isin`, `Cusip` or `Sedol`, the request fails with `INVALID_ARGUMENT` before the lookup. An identifier that resolves to the right FIGI is therefore never sent to a vendor as a symbol.
- **Second check after the fetch.**
  - `transform_data(raw, resolver)` must return `ProviderOutput::OhlcvBars { figi, .. }` with `figi` equal to the requested FIGI. A `ProviderError::Unresolved` from `transform_data` (how brapi, Tiingo and EODHD report a mismatch on `main`, e.g. `src/brapi/mod.rs:589-599`), or a different `figi`, fails the job with `IDENTITY_MISMATCH`, and nothing is written.
  - COTAHIST resolves `CODNEG` per row, so a mismatch shows up there as zero bars for the FIGI (`row_count = 0`).
- **Which FIGI is stored.** The vendor EOD series of the M1 routes are exchange or consolidated daily series. The host stores them only under the requested FIGI, and that FIGI must be the listing family's **canonical** FIGI (SPEC-0025 `FigiFamily.canonical`, the topic key). The listing check compares canonical FIGIs, so an exchange-level or share-class alias is canonicalized by SPEC-0025 before the comparison and never becomes a second storage key.
- **Price basis (D3, binding).** M1 persists only bars whose prices the producer read from the vendor's **as-traded** fields.
  - **brapi.** The host runs the TET steps itself: `transform_query`, `extract_raw`, then the public `Brapi::parse_bundle(&raw, resolver)`. It reads `BrapiOutput.bar_basis`. If the basis is `BarBasis::ReconstructedFromAdjusted` (brapi refused `includeRaw`, or a row had no `raw*` fields), the job fails with **`PRODUCER_BASIS`** and writes nothing. The reason: the reconstruction multiplies adjusted prices by share steps taken "whatever its known_at" (`src/brapi/mod.rs:405-420`), so a split announced for a future ex-date would be built into stored "raw" history. Such a bar could never be corrected later (§0.5.6 step 3, SA-7 earliest-capture dedup). The generic `DataProvider::transform_data` (`:875-885`) drops `bar_basis`, so M1 never calls it for brapi.
  - **Tiingo and EODHD** read only the unadjusted `open/high/low/close/volume` and never the `adj*` or `adjusted_close` fields (`global/tiingo/mod.rs:6-9`, `global/eodhd/mod.rs:15-17`). **COTAHIST** is the exchange's own as-traded file.
  - The M1.1 handoff re-checks these four facts against `main` at branch time and records them. A connector whose basis cannot be shown to be as-traded is not routed.
  - **The B3 route after a `PRODUCER_BASIS`.**
    - `includeRaw` is refused per brapi **plan**. So when a `PRODUCER_BASIS` job's `MeteredTransport` attempt log shows the refusal (an HTTP 400 or 403 on the first call, followed by the second call without `includeRaw`, `brapi/mod.rs:845-866`), the host marks the brapi credential **`plan_lacks_include_raw`**. The mark is kept in host memory and in the `brapi_plan_marks` array of the host state file of §0.5.5. A `PRODUCER_BASIS` caused only by rows without `raw*` fields sets no mark. The mark lasts until the brapi key is replaced through `vault.put_secret` or 24 h pass.
    - While it is set, the B3 route **skips brapi**: it uses `b3_cotahist` when the user opted in, and otherwise refuses with the new reply code **`PROVIDER_PLAN_UNSUPPORTED`**.
    - The host pushes one `HostEvent::ProviderHealthChanged { provider_id: "brapi", state: Degraded, detail: Some("plan_lacks_include_raw") }`, so the desktop can tell the user to opt in to COTAHIST or change plan.
    - F-BR (SPEC-0006 A4) makes `bar_basis` count only the bars that pass `parse_bundle`'s visibility and window checks, so a dropped row without `raw*` fields never triggers `PRODUCER_BASIS`.

#### 0.5.5 `provider.trigger_sync` for `ohlcv_daily` (demand-driven ingestion)

```rust
// sentinel_core::shp1 (serde, JSON control payloads)
pub struct TriggerSyncReq {
    pub dataset: String,                 // "ohlcv_daily" in M1
    pub figi: String,                    // canonical FIGI (Figi::parse)
    pub ticker: String,                  // ^[A-Za-z0-9_-]{1,32}$ (no '.', which EODHD rejects)
    pub exchange: String,                // ^[A-Z0-9]{2,8}$: a SPEC-0025 §4.1.4 token (MIC, alias or composite)
    pub start: Option<String>,           // "YYYY-MM-DD", inclusive
    pub end: Option<String>,             // "YYYY-MM-DD", inclusive
    pub force: bool,                     // bypasses only the catch-up cooldown; never the need, a budget,
                                         // the per-FIGI force interval, the failure cooldown or single-flight
}
pub struct TriggerSyncResp {
    pub job_id: String,                  // 32 lowercase hex chars, random; empty for Fresh
    pub state: SyncState,
}
#[serde(rename_all = "snake_case")]
pub enum SyncState { Accepted, Joined, Fresh }
```

- **Clock.** `requested_at` is the host clock read when the request is **received**. It is the identity `as_of`, the base of `L*`, the `ProviderRequest.as_of_date` and the forming-bar bound of §0.5.6. A job that waits in the queue keeps it.
- **Order (binding).** The handler runs these steps in order, and every failure is a synchronous `FrameKind::Error` reply to the request. These codes are **not** `JobFailed` codes.
  1. **Validation** (`INVALID_ARGUMENT`):
     - `figi` must pass `Figi::parse`;
     - `ticker` and `exchange` must match their patterns (§0.5.4 "ticker must be a ticker");
     - dates must be valid, with `start ≤ end`.

     An `end` after `L*` is **clamped**, never refused.
  2. **Route** (`NO_ROUTE`, `PROVIDER_PLAN_UNSUPPORTED`). See the table below.
  3. **Credentials and opt-in** (`VAULT_LOCKED`, `MISSING_CREDENTIAL`, `OPT_IN_REQUIRED`). This is a local check with no vendor call.
     - **Force bounds** (`FORCE_TOO_SOON`, `QUOTA_EXHAUSTED`), checked only when `force` is set:
       - A forced request for a FIGI within `ohlcv_force_min_interval_ms` of the last forced request for it gives `FORCE_TOO_SOON`.
       - Past `ohlcv_forced_jobs_per_hour` forced jobs host-wide in the current UTC hour, it gives `QUOTA_EXHAUSTED`.
  4. **Identity** (`IDENTITY_UNVERIFIED`, `IDENTITY_UNAVAILABLE`; §0.5.4). This runs for every request, including one that will join a running job.
  5. **Need and freshness** (`Fresh`). The host computes the request's **need**, the labels it would add ("Window" below). An empty need returns `Fresh`, with no vendor call and no event, whether or not `force` is set.
     - **Quota reservation** (`QUOTA_EXHAUSTED`). Accepted or merged work reserves its vendor requests in the provider's quota ledger (below) before it is queued. A reservation that would cross any limit is refused with no vendor call.
  6. **Single-flight and queue** (`Joined`, `Accepted` or `BUSY`):
     - At most one job per FIGI runs at a time.
     - A request whose need is a **subset of the running job's labels to add** (that job's own need, never its fetch window, which always runs to `L*`) returns `Joined` with that job's `job_id`.
     - Otherwise the request is merged into the FIGI's single **pending follow-up job**, whose need is the union of every merged need. It returns `Accepted` with the follow-up's `job_id`, and the follow-up starts when the running job ends. It is never dropped because a narrower job happens to be running.
     - At most `ohlcv_job_queue_capacity` jobs are queued, and at most `ohlcv_max_concurrent_jobs` run at once.
     - The maps sit behind a `std::sync::Mutex` that is never held across `.await` (S2).
- **Route table** (`src/ingest/route.rs`, host-owned constants, unit-tested). Every token below is accepted by SPEC-0025 §4.1.4. Any other token gives `NO_ROUTE`.

  | `exchange` tokens | Providers, in order | `BarClock` | Session calendar | `region` |
  | --- | --- | --- | --- | --- |
  | `BVMF`, `B3` (alias), `BZ` (composite) | `brapi` (needs vault `brapi`/`api_key`), then `b3_cotahist` (needs the opt-in of §0.5.3) | `Daily { exchange_tz: Some(America/Sao_Paulo) }` | `sentinel_core::calendar` B3 | `"BR"` |
  | `XNYS`, `XNAS`, `ARCX`, `US` (composite) | `tiingo` (needs `tiingo`/`api_key`), then `eodhd` (needs `eodhd`/`api_key`) | `Daily { exchange_tz: Some(America/New_York) }` | `sentinel_core::calendar` XNYS (XNAS is its alias) | `"US"` |

  - The host takes the first provider whose key or opt-in is present. If none qualifies, the request fails with the most specific code, in this order of precedence: `VAULT_LOCKED`, `MISSING_CREDENTIAL`, `OPT_IN_REQUIRED`. The host pushes `HostEvent::ProviderHealthChanged` once per state transition and never retries in a loop (§4.4.2).
  - A vendor or transport error on the chosen provider fails the job (`UPSTREAM` or `RATE_LIMITED`). It never falls through to a second paid provider in the same job.
- **Freshness short-cut.**
  - The **latest knowable label** `L*` is the largest `00:00:00Z` label whose `bar_known_at_ns(·, route_clock) <= requested_at`. That is `00:00Z` of (the civil date of `requested_at` in the exchange zone) − 1 day.
  - The **latest knowable session** `S*` is the last session `≤ L*` in the route's session calendar.
  - **Labels are sessions.** Every need is a set of **sessions** of the route's session calendar (§0.5.6 step 1 names the session test). Below the holiday-table floor, or on a calendar error, the need uses **weekdays** (Monday to Friday) instead of sessions, never calendar days. A weekend in a requested range is therefore never "missing", and neither is a modelled holiday.
  - The need has two sides, computed against the stored coverage `[min, max]` read from disk and the **history floor** below:
    - **catch-up**: the sessions in `(max, min(end_label, S*)]`;
    - **backfill**: the sessions in `[max(start_label, floor), min)`. It is empty when `start` is absent and coverage exists, or when `start ≥ min`.

    **Without coverage**, the need is the sessions in `[max(start_label, floor), end_label]`, and it is empty when `floor > end_label`. It counts as a catch-up for the cooldown below, so it is also empty, unless `force` is set, while a job for this FIGI ended less than `ohlcv_sync_cooldown_ms` ago.
  - **History floor (per `(FIGI, provider)`).**
    - **Where it may be recorded.** Only from a window that reached **below** the stored coverage: a backfill window whose start `s < min`, or the first window of a FIGI with no coverage. **A catch-up window never records or raises a floor**, so an ad-hoc closure or a truncated catch-up answer cannot block older history.
    - **What is recorded.** If the earliest label the vendor returned is `e > s`, the host records `floor = e`, clamped to `floor ≤ min` when coverage exists. A no-coverage first window that returned no bar at all records `floor` = the window's `end_label` + 1 session, so a FIGI the vendor has no data for is not re-fetched on every request.
      - *Definitions (issue #90 errata).* `s` is the start of the **job's** fetch window, and `e` is the earliest label across the **whole job's** provider output. For a COTAHIST job this means across all its year chunks, never per chunk. `e` counts every bar that passed step 1 of §0.5.6, so it is a returned bar, whether or not steps 2 and 3 later dropped it. A floor is recorded only when the job **completes**. A job that fails for any reason (for example `PRODUCER_STAMP` or `STORAGE` after the vendor answered) records no floor, so the next request probes again. Both rules err towards probing, as the corrupt-file rule below does.
      - *Bounded cost of a zero-bar first window.* The next session moves `L*`, and the need becomes non-empty again, so a FIGI the vendor has no data for is probed about **once per session per viewed FIGI**. The cooldown and the quota ledger bound this. It is accepted, because a vendor may start covering a listing at any time.
    - **How long it holds.** Backfill below the floor counts as **satisfied** for `ohlcv_history_floor_ttl_ms` (default 7 days, range `3_600_000..=2_592_000_000`). After that it is probed once more, because vendors add history.
    - **`force` bypasses the floor.** A forced request treats the floor as absent, and stays bounded by the force interval, the forced-jobs cap and the quota ledger (step 3 of "Order").
    - **Storage.** The floor lives in the host state file `<data_root>/host/history_floor.json`, one row per `(FIGI, provider)` with `floor` and `recorded_at`, plus the `plan_lacks_include_raw` marks (§0.5.4) in a separate `brapi_plan_marks` array. It uses the same writer rules as the quota ledger. A corrupt file is treated as "no floors, no marks", which errs towards probing once, never towards blocking.
  - **Ad-hoc closures** that the calendar does not model (for example 2001-09-11 or 2025-01-09 on XNYS) can make `S*` a day without a bar. The catch-up for that day then re-checks at most once per cooldown, which is a bounded, documented cost of one request per viewed FIGI per cooldown. It never makes a weekend or a modelled holiday a need.
  - **The catch-up side is empty** when coverage has `max ≥ S*`, or, unless `force` is set, when any job for this FIGI **ended**, completed or failed, less than `ohlcv_sync_cooldown_ms` ago (kept in memory). **The cooldown never empties the backfill side**: an older `start` is always fetched.
  - `Fresh` therefore means "the stored bars already cover what this request asks for", never "something was fetched recently".
  - Coverage is read from disk, so the result survives a restart. A calendar error (a year outside the table) makes `S*` unknown. The catch-up side then uses `end_label`, so the host never assumes freshness.
  - **Failure cooldown.**
    - After a job fails with `PRODUCER_STAMP`, `PRODUCER_DUPLICATE`, `PRODUCER_BASIS`, `PRODUCER_PARSE` or `IDENTITY_MISMATCH`, any request for the same `(FIGI, provider)` within `ohlcv_sync_cooldown_ms` is refused with that code and makes no vendor call, `force` included.
    - After `UPSTREAM` or `RATE_LIMITED`, the same holds for `ohlcv_upstream_cooldown_ms` (new field, default `60_000`, range `10_000..=3_600_000`). For `RATE_LIMITED` the cooldown is host-wide for that provider, and it is extended to any `Retry-After` the gateway saw.

    This stops a broken or throttled producer from being retried in a loop.
  - `PRODUCER_PARSE` is the new job code for a producer's parse error (`ProviderError::Parse`), including the F-BR epoch guard.
- **Vendor symbol.** Built from the verified listing:
  - brapi and Tiingo use `ticker` as is;
  - EODHD uses `EodhdSymbol::new(&ticker, "US", CurrencyCode::parse("USD")?)`;
  - COTAHIST takes no symbol map; it resolves `CODNEG` through the resolver.
- **Connectors and gateways.**
  - At boot the host builds one `Arc<HttpGateway>` per provider through `ProviderRegistry::gateway` and reuses it for every job. The rate limiter, breaker, admission and single-flight state are therefore shared across jobs.
  - Each job builds its connector with the public constructor and a **one-entry** symbol map `{figi → symbol}`. COTAHIST is built with `B3Cotahist::with_config(gateway, CotahistConfig { allow_automated_download: true, ..Default::default() })` only while the opt-in grant is present.
  - Per-connector in-process quota counters (brapi `MonthlyBudget`, EODHD `DailyCallQuota`, the Tiingo caps) restart with each job, so on their own they bound nothing across jobs. The **quota ledger** below is the binding bound. Cross-spec need **X-26-PA2-1** (long-lived connectors) would make the connectors' own counters effective again; the ledger stays either way.
- **Quota ledger (host-owned, binding).**
  - **Key.** One ledger per **`provider_id`**, whatever key is stored.
    - Re-saving the same key, or replacing it, never resets a count. Replacing a key on a bigger plan is under-used until the period ends, which is conservative.
    - Keying by the vault `updated_at` was rejected: `put_secret` rewrites it even for an unchanged key (`vault/mod.rs:147-151`).
    - Each profile has its own data root, so profiles never share a ledger.
  - **Limits.** Host constants mirror the vendor plans and the connector defaults on `main`:
    - **brapi:** `BrapiConfig::default().monthly_budget` requests per UTC calendar month;
    - **Tiingo:** 50 requests per UTC hour, 1,000 per UTC day and 500 distinct symbols per UTC calendar month (`global/tiingo/provider.toml`);
    - **EODHD:** `DEFAULT_DAILY_CALL_BUDGET` (100,000) calls per UTC day.

    - **COTAHIST** has no vendor quota, but each request downloads a large public archive, so the host bounds it with its own ledger: at most **12 archive downloads per FIGI per UTC day** and **60 per host per UTC day**. Past that, the request returns `QUOTA_EXHAUSTED`.
  - **Accounting model.** For each provider and period, **`used = charged + outstanding_reserved`**. A limit is crossed when `used` would exceed it.
  - **Admission reservation (worst case).** Before a job is queued, it reserves its worst case into `outstanding_reserved`, tagged with its `job_id`:
    - `logical calls per window × (1 + 4 + 2)` attempts, for the 4 throttled and 2 transient retries of `http/retry.rs:10-12`;
    - logical calls: **brapi 2** (`includeRaw` and the refusal retry), **Tiingo 1**, **EODHD 1**. The host builds EODHD with `EodhdConfig { include_corporate_actions: false, .. }`, because M1 stores no corporate actions; the default is `true`, which makes 3 calls (`global/eodhd/mod.rs:92`, `:640-645`);
    - COTAHIST: one per year chunk, in its own ledger;
    - for Tiingo, its symbol in the month's symbol set (a symbol already in the set costs nothing).

    A reservation that would make `used` cross a limit, including a 501st distinct Tiingo symbol in a month, is refused with `QUOTA_EXHAUSTED` and no vendor call. A job with an empty need reserves nothing and makes no vendor request.
  - **Every wire attempt is charged, against its own job.**
    - The host builds each provider's gateway through `ProviderRegistry::gateway(id, transport)` with its own **`MeteredTransport`**, a host-owned wrapper of the production `Arc<dyn HttpTransport>`.
    - The job's id reaches it through a `tokio::task_local!` `CURRENT_JOB` that the job sets around its connector calls.
    - Before **each** wire attempt, including every gateway retry, `MeteredTransport` moves one unit of that job's reservation from `outstanding_reserved` to `charged`, **with no limit check**, since the unit was admitted already.
    - Only an attempt **beyond** the job's reservation is limit-checked. Such an attempt is impossible with the worst case above, and is a defect guard.
    - The charge goes to the period of the **actual send** (UTC hour, day and month at that instant).
    - The ledger therefore counts what the vendor counts: retries, the brapi `includeRaw` second call (`brapi/mod.rs:845-866`) and EODHD's per-window calls.
    - **Refusal.** If an over-reservation charge would cross a limit, `MeteredTransport` returns `ProviderError::Policy("quota ledger exhausted")` without sending. That error has no `transport_kind`, so the gateway neither retries it nor counts it in its breaker (`http/gateway.rs:473-482`). The job fails with the job code **`QUOTA_EXHAUSTED`**, which arms **no** vendor `Retry-After` cooldown.
    - **Pre-send failures are refunded.** A DNS failure, or a connection refused before any byte is written, refunds that attempt's charge back to the job's reservation, mirroring the gateway's own `budget.refund()`. Timeouts after send stay charged.
    - **Settlement.** When the job ends, its unconsumed reservation is released, in the period it was taken in. At boot, after the HOST_RESTARTED sweep, every reservation left on disk (each is stored with its `job_id`) is dropped, and its charges stay.
  - **Persistence (write-ahead, single writer, fail closed).**
    - **Single writer.** Each provider's ledger has exactly one writer: a host task that applies reservations, charges, refunds and releases in arrival order from a bounded channel, and replies only after the write is durable. The in-memory counters are owned by that task, so no `std::sync::Mutex` is held across the write (S2). Every snapshot carries a monotonically increasing `seq`.
    - **Write.** Each snapshot is written to a unique temp file `<provider_id>.json.<seq>.tmp` in `<data_root>/host/quota/`, mode `0600`. The temp file is `sync_all`ed and renamed over `<provider_id>.json`, then the folder is `sync_all`ed on Unix. A charge counts only once this has returned, and only then is the wire request sent. At boot, stale `*.tmp` files in that folder are removed.
    - **Windows residual (documented).** `std` offers no folder sync on Windows, and `std::fs::rename` is not write-through. A power loss right after a rename can lose that last snapshot, so the ledger may under-count by the attempts in flight at that moment (at most `ohlcv_max_concurrent_jobs` × 7). This is accepted. A write-through rename (`MoveFileExW` with `MOVEFILE_WRITE_THROUGH`) would need a new Windows dependency and an S6 review.
    - **Write failure.** A sharing violation on the Windows rename is retried at most 5 times over 250 ms. If it still fails, that provider refuses new work with `STORAGE` until a write succeeds.
    - **Initialisation per provider.** At first boot on a data root, the host creates `<data_root>/host/quota/` and, for **every provider in the route table** (`brapi`, `b3_cotahist`, `tiingo`, `eodhd`), a zero ledger file. Only then does it write the `initialized` marker, which lists those provider ids. All are `sync_all`ed. A provider added to the route table later is created at zero on the next boot and added to the marker, so a provider first used later never boots exhausted.
    - **Format.** Every ledger file carries `"version": 1`.
      - A file with a **higher** version (written by a newer binary) is treated as corrupt.
      - A file with a **lower** version is migrated forward on load. A migration that loses no count is required whenever the version changes.
    - **Missing or corrupt file at boot: the fail-closed state.** If a provider is listed in the marker but its file is missing, unparsable or of an unknown version, its counts cannot be recovered, and that provider's ledger is **fail-closed**:
      - every reservation for that provider is refused with `QUOTA_EXHAUSTED`, in every period (hour, day and month, and for Tiingo the month's symbol set), so no vendor request is made;
      - the host leaves the file exactly as it found it (missing, truncated or of a newer version) and writes nothing for that provider, so the state survives a restart and a period change, and a newer binary's file is never overwritten;
      - at each boot it pushes `ProviderHealthChanged { provider_id, state: Degraded, detail: Some("quota_ledger_failclosed") }` once, so the UI can explain the lockout.

      Only the supported reset below ends the fail-closed state.
    - **Clock corrections.** A stored period at most one period ahead of the current clock is treated as the current period. A larger jump forward refuses work for the current **hour and day only**, never for the month, so a clock correction cannot lock a monthly plan for weeks. The counts are still known in that case, so it is **not** the fail-closed state and the reset does not apply to it. It ends by itself when the day ends.
    - **Supported reset (the recovery path).** The new op **`quota.reset_provider { provider_id }`** (role `Desktop`) and the desktop command `reset_quota_ledger(providerId)` (SPEC-0006 A4.1.4) end one provider's fail-closed state. *(Corrected by the issue #90 errata: the reset no longer zeroes a ledger.)*
      - **Only while fail-closed.** The ledger writer task accepts it only while that provider's ledger is fail-closed. On a healthy ledger it returns `QUOTA_RESET_REFUSED`, writes nothing and changes no count. An unknown or non-route `provider_id` returns `INVALID_ARGUMENT`. The reset is not rate-limited. The precondition alone bounds it, because a reset leaves the ledger healthy, and then a second reset is refused.
      - **It never hands back quota.** The reset clears only the fail-closed state, and it never zeroes or lowers a count. Fail-closed means the counts could not be read, so the reset restarts the ledger conservatively. It writes a new `version: 1` file (the normal write rules above) in which each current period is charged at its **full limit**:
        - brapi: the month at `monthly_budget`;
        - Tiingo: the hour at 50 and the day at 1,000, with the month's symbol set marked `symbols_saturated: true`. While a month's set is saturated, no symbol is admitted in that month, including one used earlier in it, because the earlier set is unknown;
        - EODHD: the day at 100,000;
        - COTAHIST: the host day at 60.

        Each period then resumes at its own next boundary. brapi resumes on the next UTC month, and EODHD and COTAHIST on the next UTC day. Tiingo resumes on the next UTC month: every Tiingo request needs its symbol admitted to the month's set, and that set is saturated. The cost is that the provider may stay unused for the rest of the period, which is the conservative side: whatever the vendor counted before the file was lost, the host adds nothing in that period. Across any number of corruptions and resets, the host's own sends in a period therefore never exceed the plan.
      - **Live jobs.** A fail-closed provider admits no job, so it holds no `outstanding_reserved` entry when the reset runs. The new file starts with `outstanding_reserved = 0`.
      - **Audit.** The reset appends `{ at }` to a `resets` list in the new file. It writes one `tracing` info line that carries only `provider_id` and the timestamp, and pushes one `ProviderHealthChanged { provider_id, state: Degraded, detail: Some("quota_ledger_reset") }`, because the provider stays exhausted until its periods end.
      - The UI must first show a confirmation that says the provider stays unavailable until the listed period boundaries.
      - Deleting the folder by hand is not a supported path. Same-user tampering is outside the trust boundary (ADR-0001 §4.1, SPEC-0027 R5).
    - The ledger is host state, not analytical data, so SPEC-0003 A3 rule W4 does not apply to it.
- **Window.**
  - `end_label = min(end or L*, L*)`.
  - Without coverage, `start_label` is `start`, or else `end_label` minus `ohlcv_default_history_years`.
  - With coverage `[min, max]`, the **labels to add** are exactly the need: catch-up and backfill, as defined under "Freshness short-cut". Nothing inside `[min, max]` is ever re-fetched for storage.
  - **Fetch window:** one `ProviderRequest { topic: MarketQuote(figi), as_of_date: requested_at, start: <first label needed>, end: L* }`. The window always ends at `L*`, because brapi's `range` is relative to today and sized from the window length (`range_for`, `src/brapi/mod.rs:442`), so a window ending in the past would return recent bars only. The labels outside the two sets above are dropped by §0.5.6 step 3.
  - **COTAHIST** rejects cross-year windows (`official/b3_cotahist/mod.rs:278`), so it is fetched as calendar-year chunks:
    - catch-up chunks in **ascending** year order;
    - backfill chunks in **descending** year order, ending at `min`;
    - each chunk is written (§0.5.6) before the next one is fetched.

    A failure therefore leaves the stored coverage contiguous, with no skipped year inside `[min, max]`, and the job fails at that chunk. Without coverage, chunks are fetched and written in **ascending** year order, and the job stops at the first failure.

#### 0.5.6 Persistence of a job (Rules D3, S2, S3/D4, single writer)

For each provider output (each COTAHIST chunk, otherwise the one window), **in this order**, before any write:

1. **Daily-label convention (CS-35-13) and session check.** These apply to every bar inside the labels to add. Bars outside them are dropped first and counted under step 3, so they can never fail a job.
   - The label must satisfy `timestamp_ns % 86_400_000_000_000 == 0`.
   - Its UTC date must be a **weekday** (Monday to Friday) on **every** route and at **every** date. This test needs no holiday table, so no floor ever skips it.
   - Its UTC date must also **not be a modelled holiday** of the route's calendar:
     - **B3 route:** `sentinel_core::calendar::B3Sessions::is_session(date)` (which also checks the weekday).
     - **US route:** `!sentinel_core::calendar::holidays(&CalendarId::Mic(XNYS), date.year())?.contains(&date)`. XNYS has no public `is_session` on `main`.
     - **Holiday-table floor.** Only the **holiday** lookup is skipped below the floor, and each skip is counted in `host_ohlcv_calendar_unchecked`.
       - **US:** 1998-01-01. `rules::nyse` applies today's holiday rules to every year (`date_coverage = Approximate`, `calendar/rules.rs:128-149`). Before 1998, NYSE stayed open on Martin Luther King Jr. Day, and before 1971 several other holiday rules differed.
       - **B3:** its calendar's own range error (`B3Sessions::VALID_FROM`, 1998-01-01).
       - A calendar error in any year skips the holiday lookup the same way.
     - **Why skipping only the holiday lookup is D3-safe.** On `main`, `bar_known_at_ns` (`crates/sentinel-core/src/ohlcv.rs:70-104`) reads **no** calendar. It returns 00:00 of the **next civil day** in the exchange zone (`date().tomorrow()` in `exchange_tz`), not the next exchange day.
       - For a correctly labelled bar, a real session, 00:00 local of the next day is after that session's close. So a bar on a holiday the floor cannot see (such as a pre-1998 MLK Monday, which was a real session) still becomes knowable only after it closed.
       - The dangerous mis-stamp is a session shifted onto a **weekend** day (for example Monday's bar labelled Sunday, knowable at Monday 00:00 local, before Monday's open). The weekday test, which runs at every date, refuses it.
       - **A shift onto an earlier weekday is not caught here** *(issue #90 erratum)*. If Tuesday's forming bar is labelled Monday, it becomes knowable at Tuesday 00:00 local, before Tuesday's open, which is look-ahead. The weekday and holiday tests cannot see it. On a one-session catch-up with a consistent one-day shift, the real bar also falls outside the labels to add, so step 3 drops it and `PRODUCER_DUPLICATE` does not fire. The host trusts the vendor's trade date. Only producer dating guards against weekday shifts: F-BR's epoch guard for brapi, and the exchange-date strings of Tiingo, EODHD and COTAHIST. A vendor that shifts its dates is a vendor bug, to be fixed in its producer.
       - Capping backfill at 1998 was rejected, because it would hide real history the vendor provides.
   - A label that fails the weekday test or the holiday check fails the whole job with `PRODUCER_STAMP`, and nothing more is written.
   - The host never re-stamps a vendor bar: re-stamping belongs to the producer (F-BR for brapi).
2. **Forming-bar filter (D3).**
   - `known_at_ns = bar_known_at_ns(bar, route_clock)`. Bars with `known_at_ns > min(requested_at, captured_at)` are dropped and counted in `host_ohlcv_forming_dropped`. `captured_at` is the host clock read when `extract_raw` returned.
   - The `min` keeps the bound valid even if the wall clock steps backward between the two reads, so every kept bar also passes storage's own `known_at_ns <= captured_at` check (SPEC-0003 A2).
   - The host never relies on a producer's visibility guard: the EODHD, Tiingo and COTAHIST guards use the end of the UTC day (X-06-A3-2), which is earlier than D3's date-only instant.
   - With a well-behaved producer that honours `end = L*`, this filter drops nothing. It exists for producers that do not.
3. **Window and no overlap.** Bars outside the labels to add (§0.5.5 "Window"), or inside the coverage `[min, max]` read just before the write (`ParquetWriter::ohlcv_coverage`, SA-9), are dropped and counted in `host_ohlcv_overlap_dropped`. Duplicate labels inside one provider output fail the job with `PRODUCER_DUPLICATE`.
4. **Write.** Bars are grouped by the calendar year of the label. Catch-up years are written in ascending order and backfill years in descending order. Each group goes through `ParquetWriter::write_raw_ohlcv(figi, AssetClass::Eq, region, &OhlcvProvenance { source_provider, clock: route_clock, captured_at }, bars)` (SA-7, SA-9), with `region` from the route table.
   - Raw bars only (D3). Corporate actions in the same vendor response are **not** persisted in M1. `fetch_ohlcv_arrow` already answers `AdjustmentUnavailable` for adjusted modes.
   - Steps 3 and 4 run under the job's per-FIGI single-flight slot, so no other host job can write the FIGI between the coverage read and the write.
5. **Bookkeeping.** `StateStore::put_ingestion_job(IngestionJob { job_id, provider_id, status, updated_at })` at each transition. `status` is `queued`, `running`, `completed` or `failed:<JOB_CODE>`, for example `failed:UPSTREAM`. It is a fixed encoding, so no new column is needed. Then exactly one terminal push:
   - `HostEvent::DataReady { job_id, provider_id, dataset: "ohlcv_daily", partition_paths, row_count, completed_at }`, with paths relative to `parquet_root`, **or**
   - `HostEvent::JobFailed { .. }`, with one of these job codes: `UPSTREAM`, `RATE_LIMITED`, `QUOTA_EXHAUSTED`, `PRODUCER_STAMP`, `PRODUCER_DUPLICATE`, `PRODUCER_BASIS`, `PRODUCER_PARSE`, `IDENTITY_MISMATCH`, `STORAGE`, `CANCELLED`, `HOST_SHUTTING_DOWN`, `HOST_RESTARTED`.

   A job that keeps zero bars completes with `row_count = 0` and no partition.
   - Coverage on disk is the source of truth. If the bookkeeping write fails after a partition was committed, the host still pushes `DataReady` and logs the bookkeeping failure, redacted.
   - At boot, before it accepts connections, the host calls `StateStore::fail_unfinished_ingestion_jobs("failed:HOST_RESTARTED", now)`, a SPEC-0003 A3.1 method covered by the §0.3 item 4 pre-flight. It turns every `queued` or `running` row left by an earlier run into `failed:HOST_RESTARTED`. M1 needs no storage edit of its own.
   - A job whose need is empty makes **zero** vendor requests.

All Parquet work goes through `ParquetWriter`, which runs inside `spawn_blocking` (S2). The host never opens `analytical.duckdb` (§4.4.3, SA-9). No frame carries bar rows. Every response or event is a small control payload, so S3/D4 hold with zero analytical JSON.

#### 0.5.7 Minimal `VaultHost` (M1)
- §4.5.1 as written, except `VaultCredentialSource`, which arrives with M2.
- The `Vault` is opened through whichever constructor is on `main`: SPEC-0003 `Vault::open` / `open_with_key_material`, or the SPEC-0027 v2 equivalents.
- `VaultProviderCredentials` reads `(provider_id, "api_key")` for `brapi`, `tiingo` and `eodhd`, per job, through `get_secret_internal`. It copies the value into `sentinel_providers::http::SecretString` and drops the storage copy at once.
- The vault starts locked at every boot. Unlock arrives only through the binary-secret `vault.unlock` frame (sub-op 1 passphrase, or sub-op 2 key material). The host is the **only** process that holds an unlocked `Vault` for this `state.sqlite3` (SPEC-0027 A2 multi-process rule).

#### 0.5.8 Rule-by-rule guarantees kept in M1
- **S1:** the M1 host links core, storage and providers only. `check_deps.py` (`N+4` self-test cases, 37 on `main` @ `441e81f`; 10 members), `HOST_CARGO_TOML_CLEAN_OK` and `HOST_TREE_CLEAN_OK` all pass.
- **S2:** no blocking call on a runtime worker; all storage I/O goes through `sentinel-storage`'s `spawn_blocking` paths; no lock is held across `.await`; there is no `.unwrap()` or `.expect()`.
- **S3/D4:** control frames only; bars are read by the desktop through Arrow IPC (SPEC-0006 §4.4).
- **S4/D2:** M1 publishes no DataHub envelope at all, so no second injection path can exist. Live envelopes arrive with M2 through §4.4.1.
- **S5:** §4.5.1 redaction, binary-secret frames, the canary scan of §0.7, and no key in argv or env.
  - The host installs a panic hook before anything else. It logs only the panic location and a redacted message through the redacting `tracing` layer, and never the default panic text to stderr, so a panic message that carries a URL or key goes through the same scrubber.
  - Nothing else writes to stderr outside `tracing`.
- **S6:** no new licence class. The §4.7 table minus `sentinel-llm` and `futures-util`.
- **D1:** both listing checks of §0.5.4, and no fetch without a verified identity.
- **D3:** the forming-bar filter, `known_at_ns` per row (SPEC-0003 A2), and raw prices only.
- **D5:** every `DataReady` carries `provider_id` and `completed_at`. The desktop shows the EOD badge `*` (SPEC-0006 A4). Vendor data persisted locally is the user's own BYOK data and never leaves the machine (`crates/sentinel-providers/AGENTS.md` §4). Exports stay governed by the SPEC-0028 policy registry.

### 0.6 M1 Out of Scope
Everything listed for M2 in §0.2. Also out of scope: intraday bars in `raw_ohlcv` (there is no interval column; SPEC-0035 CS-35-13), any MIC outside the §0.5.5 table, corporate-action persistence, scheduled or background refreshes (every M1 job starts from a desktop request), and Tauri sidecar bundling (SPEC-0006 A4 §A4.4).

### 0.7 M1 Binary Acceptance Criteria
- [ ] **S1.**
  - `python3 tools/check_deps.py --self-test` prints `CHECK_DEPS_SELF_TEST_OK <N+4> cases`, where `N` is the count on `main` at branch time: 33 on `main` @ `441e81f`, so `37 cases`. The four `sentinel-host` cases of §4.1 are appended after the existing ones.
  - `python3 tools/check_deps.py` prints `CHECK_DEPS_OK 10 workspace members satisfy Rule S1 (direct + transitive)`.
  - `crates/sentinel-host/Cargo.toml` names no `sentinel-llm`.
  - `HOST_CARGO_TOML_CLEAN_OK`, `HOST_TREE_CLEAN_OK`, `HOST_SRC_HYGIENE_OK` and `HOST_NO_TEST_SEAM_IN_MAIN_OK` (§6, §0.5.4) pass.
- [ ] **Codec.** `cargo test -p sentinel-core shp1::` passes:
  - the §7 golden fixtures, which include the A1.1 items (§0.5.1);
  - a round-trip of `TriggerSyncReq`, `TriggerSyncResp` and `HostEvent::JobFailed`.
- [ ] **Transport and auth.**
  - The §7 handshake, malformed-frame and Windows-mode criteria pass for supervised mode, and `--mode daemon` exits `2`.
  - A `Squant` client gets `FORBIDDEN_ROLE` on every op except `health.ping` and `llm.*`, and `NOT_AVAILABLE` on `llm.*`.
  - A `Desktop` client gets `NOT_AVAILABLE` on `datahub.subscribe`, `datahub.unsubscribe` and `datahub.request_snapshot`, with no side effect.
- [ ] **Profile isolation.** `serve --profile dev --data-root <fake production root>/x` exits `2`, and the fake production root still has zero entries (no lock file, no `-wal`, no Parquet folder).
- [ ] **D1.**
  - Under `CanonicalPassthroughResolver`, `provider.trigger_sync` for `PETR4`/`B3` returns `IDENTITY_UNVERIFIED`, and the scripted transport records **zero** requests.
  - With the `FixtureIdentity` seam (§0.5.4), which maps `(PETR4, B3)` to a fixture FIGI, a request whose FIGI differs returns `IDENTITY_UNVERIFIED` with zero requests.
  - A `ticker` that is a FIGI or an ISIN returns `INVALID_ARGUMENT`.
  - A scripted `ProviderError::Unresolved` from `transform_data` fails the job with `IDENTITY_MISMATCH`, and no file is written.
- [ ] **D3, through the brapi connector after F-BR (V2 vector of SPEC-0006 A3).** Scripted brapi daily bars run up to trade date `2026-03-02` (stamped `00:00Z`), on route `B3`:
  - with `requested_at = 2026-03-03T02:59:59Z`, `L* = 2026-03-01`, the `ProviderRequest.end` is `2026-03-01` and the `2026-03-02` bar is not persisted;
  - with `requested_at = 2026-03-03T03:00:00Z`, `L* = 2026-03-02` and the bar is persisted;
  - `query_raw_ohlcv_arrow(.., as_of = 2026-03-03T02:59:59.999999999Z)` returns no row for that label, and at `2026-03-03T03:00:00Z` it does.
- [ ] **D3, host filter, through the `OhlcvSource` double** (a producer that ignores `end` and has no guard):
  - a `2026-03-02` daily bar offered with `requested_at = 2026-03-03T02:59:59Z` is dropped, and `host_ohlcv_forming_dropped = 1`;
  - with a fake clock that reads `captured_at = requested_at − 1 s` (a backward step), a bar with `known_at = requested_at` is dropped and the write succeeds.
- [ ] **Producer stamp and session check.** Through the double:
  - a daily bar at `2026-03-02T13:00:00Z` fails the job with `PRODUCER_STAMP`;
  - a bar labelled `2026-03-01T00:00:00Z` (a Sunday) on route `B3` fails with `PRODUCER_STAMP`;
  - a bar labelled `2026-02-17T00:00:00Z` (Carnival Tuesday, no B3 session) fails with `PRODUCER_STAMP`.

  In each case the partition file set is unchanged. A bad label outside the labels to add is dropped and does not fail the job. A repeat request within the cooldown returns `PRODUCER_STAMP` with zero vendor requests.
  - **US calendar floor:** on the US route, a bar labelled `1997-01-20T00:00:00Z` (MLK Day, a real session before 1998) is kept, and `host_ohlcv_calendar_unchecked` counts it. A bar labelled `2026-01-19T00:00:00Z` (MLK Day 2026) fails with `PRODUCER_STAMP`. **A bar labelled `1997-01-19T00:00:00Z` (a Sunday, below the floor) fails with `PRODUCER_STAMP` on the US route, and `1997-01-19` fails the same way on the B3 route.**
- [ ] **Price basis.** A scripted brapi response without `raw*` fields (`bar_basis = ReconstructedFromAdjusted`) fails the job with `PRODUCER_BASIS`, and no file is written. A response with `raw*` fields (`VendorRaw`) is persisted.
  - After that `PRODUCER_BASIS`, a B3 request with COTAHIST opted in runs on `b3_cotahist`. Without the opt-in it returns `PROVIDER_PLAN_UNSUPPORTED`, and exactly one `ProviderHealthChanged { Degraded, "plan_lacks_include_raw" }` is pushed.
- [ ] **No overlap.** Two syncs with overlapping vendor windows leave each label stored exactly once, so `query_raw_ohlcv_arrow` returns strictly increasing `timestamp_ns`. The second job's `row_count` equals the number of new labels only.
- [ ] **Year split and contiguity.**
  - A window `2025-12-29 … 2026-01-05` writes exactly two partition files (years 2025 and 2026), and `DataReady.partition_paths` names both.
  - A two-year COTAHIST backfill whose older-year chunk fails leaves coverage `min` at the start of the newer year, and the next sync fills the older year.
- [ ] **Single-flight, cooldown and freshness.**
  - Eight concurrent `trigger_sync` calls for one FIGI produce one `Accepted` and seven `Joined` with the same `job_id`, and exactly one vendor request set.
  - The scripted vendor's last bar is one session **before** `S*` (vendor lag), so coverage `max < S*` after the job. A ninth call inside the cooldown then returns `Fresh` with zero requests, and `force = true` starts a new job.
  - With route `B3` and stored coverage `max = 2026-03-06` (a Friday), a non-forced call at `requested_at = 2026-03-09T12:00:00Z` (Monday; `L* = 2026-03-08`, `S* = 2026-03-06`) returns `Fresh` with zero requests. The same holds after a host restart.
  - With coverage `max = 2026-02-13`, a call at `2026-02-18T12:00:00Z` (`L* = 2026-02-17`, the Carnival Tuesday; `S* = 2026-02-13` per the B3 calendar) returns `Fresh`.
  - **Backfill is never short-circuited.** With coverage `[2021-03-08, 2026-03-06]`, a request with `start = 2015-01-01` at `2026-03-09T12:00:00Z` returns `Accepted`, inside the cooldown too, and stores labels before `2021-03-08` only.
  - **Join only when covered.** While a catch-up-only job runs, a request with an earlier `start` returns `Accepted` with a different `job_id` (the follow-up), not `Joined`. When both have ended, coverage reaches the earlier `start`.
  - **The other direction.** While a backfill-only job runs (and, separately, a job with an explicit `end` before `max`), a request with no dates and a non-empty catch-up returns `Accepted` (the follow-up), not `Joined`. Coverage reaches `S*` once both have ended.
  - **History floor.** A listing whose vendor history starts on `2017-03-01`: the first `start = 2015-01-01` request stores from `2017-03-01`. A second identical request returns `Fresh` with zero requests. A forced one probes again (one request, bounded by the force rules). After `ohlcv_history_floor_ttl_ms` (fake clock), a non-forced request probes again with exactly one request.
  - **A catch-up never sets a floor.** With coverage `[2021-12-09, 2026-12-07]`, a catch-up window that returns zero bars (an ad-hoc closure) leaves the floor unchanged, and a later `start = 2010-01-01` request returns `Accepted`.
  - **Zero-bar first window.** For a FIGI with no coverage, a first window that returns zero bars records the floor past `end_label`. An identical second request returns `Fresh` with zero requests, and COTAHIST downloads no archive. On the next session (fake clock, past the cooldown), the same request probes again with exactly one request (the bounded cost of §0.5.5).
  - **Floor only from a completed job.** A backfill whose vendor answer starts after `s`, but whose job then fails with `PRODUCER_STAMP`, records no floor. After the failure cooldown, the same request probes again. A two-chunk COTAHIST backfill records one floor for the job, from the earliest label across both chunks.
  - **Sessions, not days.** With coverage `[2015-01-02, S*]`, a request with `start = 2015-01-01` (a holiday) returns `Fresh`. So does one with `end` on a Sunday after `S*`.
  - A `force = true` request whose need is empty returns `Fresh` with zero vendor requests.
  - After a host restart with a `running` row in `ingestion_jobs`, that row reads `failed:HOST_RESTARTED`.
- [ ] **Routing, credentials and opt-in.**
  - `B3` with a locked vault and COTAHIST not opted in → `VAULT_LOCKED`, zero requests and one `ProviderHealthChanged`.
  - Unlocked vault with no `brapi` key and no opt-in → `MISSING_CREDENTIAL`.
  - After `provider.set_enabled(b3_cotahist, true)`, the job runs on `b3_cotahist`. This still holds after a host restart (the grant is replayed from `provider_entitlements`). After `set_enabled(b3_cotahist, false)`, the next request returns `MISSING_CREDENTIAL` again with zero requests.
  - `provider.set_enabled(brapi, true)` and `provider.set_enabled(kalshi, true)` each return `INVALID_ARGUMENT` and write nothing.
  - `XLON` → `NO_ROUTE`.
- [ ] **Single writer with a concurrent desktop reader.** `tests/two_process.rs` re-executes the test binary as a child.
  - The child holds `AnalyticalStore::open` (and thus `analytical.duckdb`) and queries in a loop, while the host process runs a sync.
  - The child sees zero lock errors, and its **next** query returns the new partition with no reopen.
  - The child's multi-file query is run once **before** the sync, so the repeat uses the cached prepared statement, and it still returns the new rows.
  - A second host started on the same data root exits with code **`3`** (`host_already_running`) without creating, opening or locking anything else. A configuration or profile refusal exits with exactly `2` (asserted separately).
- [ ] **W1 gate.** `cargo clippy --workspace --all-targets --locked -- -D warnings` passes with the SPEC-0003 A3.1 `clippy.toml` `disallowed-methods` list, and `python3 tools/check_w1_writer.py` (SPEC-0003 A3 W1) prints `W1_GATE_OK`, with the single allowed site in `crates/sentinel-host/src/ingest/storage_writer.rs`.
  - The host process never creates or opens a `*.duckdb` file. This is asserted by a per-process open-file check on Linux, and by an absent-file check on a data root that has no desktop.
  - W1 rule 4 allows exactly one `disallowed_methods` occurrence under `crates/sentinel-host/src`, so a host `#[cfg(test)]` unit test cannot construct a writer. **Every test that constructs a `ParquetWriter` lives under `crates/sentinel-host/tests/`** *(issue #90 erratum)*.
- [ ] **Bookkeeping.** `ingestion_jobs` shows `queued → running → completed|failed` for each job, and exactly one `DataReady` or `JobFailed` is pushed per job. No frame of the whole suite has a JSON payload above 65,536 bytes, and none carries a bar row.
- [ ] **S5.** The §7 canary run (minus the LLM canaries), with `CANARY-API-KEY-88` stored as the `brapi` key, finds zero occurrences in logs, frames, `ingestion_jobs`, the quota ledger files and the Parquet files. This includes a forced host panic whose message contains the canary in a URL query. The panic is raised through a `#[doc(hidden)]` `HostRuntimeBuilder::panic_trigger(...)` seam (§0.5.4), compiled only under `#[cfg(any(test, feature = "test-support"))]`. Release builds never enable `test-support`, and no SHP1 op can panic the host. The §6 gate `HOST_NO_TEST_SUPPORT_IN_RELEASE_OK` checks that `cargo metadata` for the release profile of `sentinel-host` enables no `test-support` feature, and that `src/main.rs` never names `panic_trigger`.
- [ ] **Quota and force.**
  - With a scripted Tiingo transport, a fake clock that advances by `ohlcv_force_min_interval_ms` (its minimum, `10_000`) between forced requests, and 1,200 forced and unforced sync requests for distinct new labels, Tiingo sees at most 50 wire requests per scripted hour and at most 1,000 per day. Every refused request returns `QUOTA_EXHAUSTED` or `RATE_LIMITED`, with no wire request.
  - **Retries are charged.** A scripted transport that answers `503` and then `200` leaves exactly 2 attempts in the Tiingo ledger for that job. One that answers `429` five times records 5, and the job ends `RATE_LIMITED`; a repeat request within `ohlcv_upstream_cooldown_ms` is refused with zero requests.
  - **EODHD** is built without corporate actions and makes 1 call per window. **brapi** with `includeRaw` refused records 2 attempts.
  - **Fail closed at boot.** With the `initialized` marker listing Tiingo, deleting `tiingo.json` (and, separately, truncating it) makes the next boot refuse Tiingo work with `QUOTA_EXHAUSTED` and zero wire requests. The refusal still holds after the scripted clock enters the next day and the next month, and after another restart, until a reset. Each boot pushes one `ProviderHealthChanged { Degraded, "quota_ledger_failclosed" }`, and the deleted or truncated file is left as it was. Re-saving the same Tiingo key does not reset the counts.
  - **No first-use lockout.** Use brapi only, restart the host, then use Tiingo for the first time: it is accepted, because its zero ledger was created at first boot.
  - **Reservation and charges reconcile.** Two concurrent Tiingo jobs leave the ledger's `charged` equal to the sum of their actual attempts, with `outstanding_reserved = 0` once both end. Seven jobs admitted in one hour reserve 49 of 50, and all seven complete with no `QUOTA_EXHAUSTED`.
  - **Single writer.** Under two concurrent jobs, the on-disk `charged` after every write equals the attempts sent so far, and `seq` increases strictly.
  - **Refunds.** A scripted DNS failure leaves the charge refunded.
  - **Reset only while fail-closed (issue #90).**
    - On a healthy Tiingo ledger with counts, `quota.reset_provider(tiingo)` returns `QUOTA_RESET_REFUSED`. `tiingo.json` is byte-identical afterwards, and no event is pushed.
    - On a fail-closed Tiingo ledger (truncated file), the reset is accepted. The new file has `version: 1`, the current hour charged at 50, the day at 1,000, `symbols_saturated: true` for the month, `outstanding_reserved = 0` and one `resets` entry. One `ProviderHealthChanged { Degraded, "quota_ledger_reset" }` is pushed, and the captured `tracing` line holds only the provider id and the timestamp. A second reset right after it returns `QUOTA_RESET_REFUSED`.
    - After that reset, Tiingo work is still refused with `QUOTA_EXHAUSTED` and zero wire requests for the rest of the scripted day. On the next day it is still refused, for any symbol, including one used earlier that month (saturated set). On the first day of the next month a request is accepted.
  - **Two resets cannot exceed a plan.** One scripted brapi month with a fake clock: send requests until `QUOTA_EXHAUSTED`, truncate `brapi.json`, restart, reset, and send again; then corrupt, restart and reset a second time and send again. The scripted transport sees at most `BrapiConfig::default().monthly_budget` wire attempts in that month. The same sequence on Tiingo within one day sees at most 1,000 wire requests that day, at most 50 in any hour, and at most 500 distinct symbols that month.
  - The 501st distinct Tiingo symbol of a month returns `QUOTA_EXHAUSTED`.
  - Counts survive a host restart.
  - A second forced request for one FIGI inside 60 s returns `FORCE_TOO_SOON`, and the 21st forced job of an hour returns `QUOTA_EXHAUSTED`.
- [ ] **Opt-in replay.** A seeded `kalshi` row with `fetch_opt_in = true` does not change the registry's grant for `kalshi` after boot, and the ignored row is counted.
- [ ] **Lifecycle.** The §7 stdin-EOF and `host.shutdown` criteria pass. An in-flight job ends as `JobFailed { code: "HOST_SHUTTING_DOWN" }`, and no partial `.parquet` file exists: there are only complete content-addressed files, or no file.
- [ ] **Offline.** The whole suite passes under the blackhole proxy of §6, with synthetic vendor fixtures only (SPEC-0028: never a real BYOK response).
- [ ] **Hygiene.** `git diff --name-only origin/main...HEAD` stays inside §0.4, with zero formatter churn.

### 0.8 M1 Performance & RAM Budget
- Handshake (`Hello` → `Ready`) **< 5 ms p95**. Cold start to listening **< 50 ms** (§5).
- One-FIGI five-year daily sync (≈1,260 bars) from a scripted transport to persisted Parquet and `DataReady`: **< 250 ms p95**, excluding vendor latency (`host_ipc_bench.rs`, bench `ohlcv_sync_5y`).
- Idle RSS (locked vault, no job) **< 35 MB**. RSS during two concurrent five-year syncs **< 64 MB** (`ram_budget` test, §5 procedure).
- Graceful shutdown **< 5 s**, target **< 500 ms**.

### 0.9 End-to-end chart gate (not an M1 criterion; recorded for the stage-gate)
A real chart for a typed ticker needs all of the following on `main`. Note that **the whole SPEC-0027 implementation is on this critical path**, not only its A2 and A3: vault v2, KDF registry, isolation and housekeeping all gate M1.1 (§0.3 item 5).
1. M1, plus M1-R (or M1 built with SPEC-0025 compiled in).
2. SPEC-0025, including its desktop hunks (`attach_identity_port`).
3. SPEC-0006 A4 milestones F-BR, A4.1 and A4.2.
4. A widget that draws `fetch_ohlcv_arrow` results **and triggers the sync**: on mount or on a symbol change it calls `request_ohlcv_sync`, then re-reads on `completed` or `fresh`. This is the SPEC-0008 `G` widget (cross-spec need X-06-A4-3).
5. A UI to unlock the vault and enter a key, or to opt in to COTAHIST (SPEC-0006 A4 §A4.3, cross-spec need X-06-A4-1).

The gate is a manual, recorded run on the owner's machine:
- type `PETR4 B3 G` (or `AAPL US G`);
- see bars up to the latest knowable session, with the `*` badge;
- restart the app and see the same bars with no vendor call (the freshness short-cut reads coverage from disk).

### 0.9.1 M1.1 implementation notes (PR #117, errata recorded with the code)
- **v0.1 owner scope.** Only brapi (B3) and Tiingo (US) are routed. COTAHIST and EODHD have no route arm, so the quota ledger set is `brapi`, `tiingo`. A B3 request that would need COTAHIST gets the brapi refusal (`VAULT_LOCKED`, `MISSING_CREDENTIAL`, or `PROVIDER_PLAN_UNSUPPORTED` after a `plan_lacks_include_raw` mark). `provider.set_enabled(b3_cotahist)` still records the opt-in, but no route uses it yet.
- **W1 forbid pass (issue #90).** The host crate has a `w1-forbid-pass` feature that compiles the single writer site out, and the constructor then fails closed. The host's forbid pass is `cargo clippy -p sentinel-host --lib --bins --locked --features w1-forbid-pass -- -D warnings -F clippy::disallowed_methods`. The normal `-D warnings` pass and W1 rule 4 prove the one site. The v0.1 live-wiring PR added this line to the `rust` job of `ci.yml` and to `PINNED_CLIPPY` in `tools/check_w1_writer.py`.
- **Forming filter order.** Step 2 runs on every bar of the output, so a forming bar outside the labels to add counts in `host_ohlcv_forming_dropped`, as the §0.7 D3 criterion expects. Steps 1 and 3 are unchanged.
- **Job resolver (D1).** The resolver passed to a connector is built per job from the listing the identity service verified: `(provider, ticker) → requested FIGI` and nothing else. A different symbol in the vendor answer is therefore `IDENTITY_MISMATCH`.
- **M1-R.** `build.rs` probes `../sentinel-providers/src/rosetta/mod.rs`. CS-5 obligations 1–4 and 6 are wired, together with rebuild-and-swap. Obligations 5 and 7 have no producer in M1, because M1 publishes no tick and does not route COTAHIST, EDGAR or CVM.
- **`QUOTA_RESET_REFUSED`** is a host constant. The frozen codec has no slot for it, and the desktop matches the string.
- **Opt-in replay count.** `StateStore` looks up one provider at a time, so the boot replay probes the allow-list and the known `kalshi` row.
- **S5 panic seam.** The panic-scrub check is a library unit test (`logging::tests`), so no `test-support` feature or `panic_trigger` builder method exists.

### 0.9.2 End-to-end chart gate: first recorded run (v0.1 live wiring, 2026-12-09)
Built debug app and host, Dev profile, throwaway vault, driven over WebView2 CDP; no owner key used.
- `PETR4 B3` resolved to `BBG000BF4R45` (`deterministic_verified`); the host's listing check passed.
- The brapi route needs a vault key before any vendor call (`MISSING_CREDENTIAL` without one). brapi serves its public test tickers (PETR4) whatever the bearer token, so the run stored a placeholder string, not a key. That request carried `includeRaw` and brapi answered with `raw*` fields, so no `PRODUCER_BASIS`.
- `request_ohlcv_sync` → `completed`, 1,246 rows, six `raw_ohlcv/asset_class=EQ/region=BR/year=2021..2026` files, one brapi ledger charge, floor `2021-12-10`. `G` drew bars to 2026-12-08 (= `S*`); the `DES` price card showed the same last close.
- After a restart, the same bars showed and the ledger was unchanged (no vendor call).
- Fixed on the way (desktop only): the `G` badge read `STALE` because the hub's initial zero-row status frame of a never-fed quote topic set the quote freshness; the chart now ignores zero-row quote frames, as `DES` already did, so the badge is `*`. A stale "Vault locked" statement showed over drawn bars after a restart (the adjustment fallback reload was not awaited). The demo label now follows the data drawn, so a cold-start fallback followed by a real re-read is no longer labelled demo.
- Still needs the owner: a run with a real brapi key (and a Tiingo key for `AAPL US G`), to confirm the plan's `includeRaw` entitlement.

### 0.10 Cross-spec needs raised by A2
- **X-26-PA2-1 — Providers owners (brapi line per SPEC-0028 §2; SPEC-0010 follow-up for EODHD and Tiingo).** Add an additive `register_symbol(&self, figi: Figi, symbol: …)` (interior mutability, never held across `.await`) so the host can keep one long-lived connector per provider and its in-process quota counters. *Until it lands:* the per-job construction of §0.5.5.
- **X-26-PA2-2 — withdrawn.** `ProviderRegistry::fetch_mode` and `grant_opt_in` already exist on `main` (`crates/sentinel-providers/src/registry/mod.rs:152-160`), and §0.5.3 uses them with an explicit allow-list.
- **X-26-PA2-3 — Decided (Tech Lead, 2026-12-09; the owner may overrule): no "dataset updated" DataHub topic in M1** (PA2-Q7). Every M1 job is started by the panel that waits for it (SPEC-0006 A4 §A4.2.2 item 5). A later milestone may revisit it.

### 0.11 Open questions for the owner (defaults apply until answered)
- **PA2-Q1 — Approve the split.** **Decided (owner, 2026-12-09): approved** as Amendment A2.
- **PA2-Q2 — Default history depth** (`ohlcv_default_history_years = 5`). **Decided (owner, 2026-12-09): 5 years.**
- **PA2-Q4 — Owners of the two UI needs on the chart gate.** **Decided (Tech Lead, 2026-12-09; the owner may overrule):** X-06-A4-3 (the `G` widget triggers `request_ohlcv_sync`) goes to a **SPEC-0008 amendment**. X-06-A4-1 (vault unlock, key entry, COTAHIST opt-in, host status) goes to a **SPEC-0020 follow-up** milestone.
- **PA2-Q3 — US route order (Tiingo before EODHD).** **Decided (owner, 2026-12-09): Tiingo first, then EODHD.**
- **PA2-Q5 — US session check before 1998.** **Decided (Tech Lead, 2026-12-09; the owner may overrule):** skip the session check for labels before 1998-01-01, counted in `host_ohlcv_calendar_unchecked` (§0.5.6 step 1). This is D3-safe, because `known_at` still comes from `bar_known_at_ns`. Capping backfill at 1998 was rejected.
- **PA2-Q6 — brapi plans without `includeRaw`.** **Decided (Tech Lead, 2026-12-09; the owner may overrule):** reconstructed bars are never stored (`PRODUCER_BASIS`). The B3 route then needs the COTAHIST opt-in, or it returns `PROVIDER_PLAN_UNSUPPORTED` (§0.5.4).
- **PA2-Q7 — "Dataset updated" DataHub topic (X-26-PA2-3).** **Decided (Tech Lead, 2026-12-09; the owner may overrule):** none in M1.

---

## 1. Goal

Deliver **`crates/sentinel-host`** (`sentinel-host`) together with the shared std-only **`sentinel_core::shp1`** wire codec, Sentinel's single out-of-process **Composition Host Runtime** that cleanly bridges local persistence (`sentinel-storage`), external data ingestion (`sentinel-providers`), entity resolution (`SPEC-0025`), and the multi-provider LLM gateway (`sentinel-llm`) **without violating Rule S1 or Rule S5**:

- `apps/desktop/src-tauri` (`sentinel-desktop`) stays **100% free** of `sentinel-providers`, `sentinel-llm`, and every HTTP/WebSocket client crate (`reqwest`, `hyper`, `ureq`, `tokio-tungstenite`);
- `crates/sentinel-providers` and `crates/sentinel-llm` stay **100% free** of `sentinel-storage` and database drivers;
- `sentinel-host` is the **sole holder of the unlocked AES-256-GCM BYOK `Vault`**, injecting zeroize-on-drop credentials per call into `sentinel-providers` connectors, `SPEC-0025`'s `RosettaService`, and `sentinel-llm`'s `LlmGateway`, while guaranteeing decrypted keys **never** leave `sentinel-host` outbound over IPC, never enter `apps/desktop` WebView or `sentinel-squant` Python worker environments, and never appear in logs (with an explicit Rule S5 **write-only inbound** exception for `vault.unlock` and `vault.put_secret` using zeroized binary payloads, §4.3.3);
- live vendor envelopes flow into `apps/desktop`'s `DataHubBroker` strictly through `SPEC-0006`'s frozen **`BrokerPublisher` / `DataHubPublisher` seam** over an authenticated, OS-native local IPC protocol (**`SHP1`** over Windows Named Pipes / Unix Domain Sockets — never TCP/HTTP), with monotonic cross-restart sequence re-stamping and zero parallel broker or second injection path;
- host health, provider health, credential status, and `DataReady` notifications travel exclusively as **`SHP1` control frames** (`FrameKind::Heartbeat` and `FrameKind::HostEvent`), honoring `SPEC-0011` §4.4.3's rule that no `MarketTickPayload` is valid on `DataHubTopic::ProviderHealth`;
- `apps/desktop` (AI cockpit) and `sentinel-squant` (`SPEC-0018` `GatewayIpcClient` and `sq.ai` broker) consume `LlmGateway` through the same local authenticated IPC endpoint under host-enforced egress policies, per-client rate/micro-USD budgets (persisted across restarts), and an append-only audit trail.

When complete, `sentinel-host` boots in **supervised** mode (Windows, Linux, macOS desktop child) and **standalone daemon** mode (Unix-only in v1), passes full offline integration suites (mutual-auth handshake, demand-driven provider ingestion into a `SPEC-0006`-faithful broker double, kill/restart sequence continuity, Parquet persistence, Rosetta Stone orchestration, vaulted LLM streaming/structured calls, `sq.ai` RBAC isolation, `stdin` EOF cleanup, secret-redaction scans) with zero live network calls, and satisfies `python3 tools/check_deps.py` (10 members, `N+4` self-test cases *(errata 2026-12-09, PR #68: `N+4` cases, where `N` is the count on `main` at branch time, appended after the existing cases; 33 on `main` @ `441e81f`, so 37)*) and `cargo deny check`.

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
- `tools/check_deps.py` *(add `"sentinel-host"` to `WORKSPACE_CRATES`, add the `RULES["sentinel-host"]` row reusing `SPEC-0011`'s `HTTP_SERVERS`, add the four self-test cases after the existing ones *(errata 2026-12-09, PR #68: `N+4` cases, where `N` is the count on `main` at branch time, appended after the existing cases; 33 on `main` @ `441e81f`, so 37)*, update the docstring table, and update output counts to `CHECK_DEPS_SELF_TEST_OK <N+4> cases` and `CHECK_DEPS_OK 10 workspace members satisfy Rule S1 (direct + transitive)`)*
- `Cargo.lock` *(member-only / host-dependency sync following `SPEC-0011` R8 rules — coordinate single lockfile sync commit so CI `--locked` stays green)*

### Protected / Read-Only Paths
- `/AGENTS.md`, `/CLAUDE.md`, `crates/*/AGENTS.md`, `apps/*/AGENTS.md` *(authoring `crates/sentinel-host/AGENTS.md` and updating `/AGENTS.md` §2 are Architect/Human pre-flight governance edits, §4.8 item 1)*
- `Cargo.toml` (root) outside the single `[workspace].members` line; `deny.toml`, `rust-toolchain.toml`, `.github/**`
- `crates/sentinel-core/Cargo.toml` and every file under `crates/sentinel-core/**` EXCEPT `crates/sentinel-core/src/shp1.rs` and the single `pub mod shp1;` hunk in `crates/sentinel-core/src/lib.rs`
- `crates/sentinel-storage/**`, `crates/sentinel-providers/**`, `crates/sentinel-squant/**`, `crates/sentinel-llm/**`, `crates/sentinel-mcp/**`, `crates/sentinel-extract/**`
- `apps/desktop/**` *(the thin desktop supervisor, `HostDataHubBridge`, `IdentityResolutionPort` client + `attach_identity_port` call, and sidecar bundling belong to `SPEC-0006` Amendment A4, the desktop host bridge, §4.8 item 4)*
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
> **Amendment A2 pointer (2026-12-09):** for milestones M1.0, M1.1 and M1-R, the gate below is **replaced** by the M1 Pre-Flight Gate of §0.3. In particular, SPEC-0012 is not required for M1. M2 uses the gate below unchanged.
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

- **Any UI, Tauri command, or WebView code** (`apps/desktop/**`, `KEYS` passphrase modal, `NASK` right-rail, `MATRIX` grid, host status banner). The thin `apps/desktop/src-tauri/src/host/` supervisor, `HostDataHubBridge`, `IdentityResolutionPort` client (`attach_identity_port`), and sidecar bundling are tracked under Cross-Spec Need §4.8 item 4: `SPEC-0006` Amendment A4 (the desktop host bridge). Merge order: `SPEC-0025` desktop hunks (they carry the CS-4 changes and define `attach_identity_port`) → the `SPEC-0006` A4 identity step (calls `attach_identity_port` exactly once). *(R9, 2026-12-08: `SPEC-0006` A3 is F-D3, and `SPEC-0025` applies the CS-4 changes in its own desktop hunks; no `SPEC-0006` amendment carries CS-4.)*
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
        Bridge["HostDataHubBridge + Supervisor (SPEC-0006 A4)"]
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
  - Add `"sentinel-host": ["sentinel-core", "sentinel-storage", "sentinel-providers", "sentinel-llm"]` to the `clean` synthetic graph in `self_test()`, and append exactly **4 new self-test cases**, numbered after the existing ones *(errata 2026-12-09, PR #68: `N+4` cases, where `N` is the count on `main` at branch time, appended after the existing cases; 33 on `main` @ `441e81f`, so 37)*, proving:
    - Case N+1: `sentinel-desktop -> sentinel-host` is rejected;
    - Case N+2: `sentinel-squant -> sentinel-host` is rejected;
    - Case N+3: `sentinel-host -> tauri` is rejected;
    - Case N+4: `sentinel-host -> axum` is rejected *(errata 2026-12-09, PR #68: numbered after the existing cases; 34–37 at `441e81f`)*.
  - Update the expected output counts to `CHECK_DEPS_SELF_TEST_OK <N+4> cases` (37 at `441e81f`) and `CHECK_DEPS_OK 10 workspace members satisfy Rule S1 (direct + transitive)`.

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
5. **Desktop Ingress (`HostDataHubBridge`, `SPEC-0006` Amendment A4 — §4.8 item 4):**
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
    6. **Expose `IdentityResolutionPort` over `SHP1`:** the `identity.resolve` handler dispatches `IdentityLookup` → `RosettaService::resolve(&lookup)` → `IdentityResolution` (converting via `sentinel_core::shp1::{IdentityLookupDto, IdentityResolutionDto}`). On the desktop side, `SPEC-0006` Amendment A4 (the desktop host bridge) implements `IdentityResolutionPort` over `SHP1` and calls `commands::identity::attach_identity_port(&app_state, port)` **exactly once** (leaving `AppState`'s synchronous `EntityResolver` slot bound to `identity.index()` per `SPEC-0025` §4.5.1 — never blocking a Tokio worker with IPC behind a sync `EntityResolver`).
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
  - `ProviderOutput::OhlcvBars { figi, bars }` → `ParquetWriter::write_raw_ohlcv` (raw OHLCV only, Rule D3; tagged with **SA-7** `OhlcvProvenance { source_provider, clock, captured_at }` as defined in `SPEC-0003` A3, where the per-row knowable instant is A2's `known_at_ns`);
  - `ProviderOutput::CorporateActions(events)` → `ParquetWriter::write_corporate_actions`;
  - `ProviderOutput::MacroObservations(obs)` → `ParquetWriter::write_macro_vintages`;
  - Raw filing/snapshot payloads (SEC/CVM/RTN) → `ParquetWriter::write_immutable_snapshot` (SHA-256 content-addressed).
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

Root `Cargo.toml`, `tools/check_deps.py`, `Cargo.lock` sync, and `crates/sentinel-core/src/shp1.rs` are **owned directly by `SPEC-0026`** (§2, §4.1, §4.3.3). The remaining governance and cross-crate amendments belong to the **Architect**, **`SPEC-0012` A1**, **`SPEC-0003` A3**, **`SPEC-0006` A4** (the desktop host bridge; `SPEC-0006` A3 is F-D3, and `SPEC-0025` applies CS-4 itself, R9), **`SPEC-0015`**, **`SPEC-0018`**, and **`SPEC-0025`**:

1. **Closed Workspace Map Governance (`/AGENTS.md` §2 + `crates/sentinel-host/AGENTS.md` — Architect + Human ADR, Pre-Flight):**
   - Authorize `crates/sentinel-host/` in `/AGENTS.md` §2 as Sentinel's out-of-process composition host runtime (closing Open Risk `R2` and Gap `G1`).
   - Author `crates/sentinel-host/AGENTS.md` documenting its role as sole vault holder, zero UI/Tauri imports, zero direct HTTP/DB/chrono declarations, and zero TCP listeners.
2. **`SPEC-0012` Amendment A1 (VaultKeyName Reconciliation & Config Rebuild — Pre-Flight):**
   - Rename `vault_key.provider_id` in `SPEC-0012` §4.3–§4.4 manifests from dotted `"llm.anthropic"` / `"llm.openai"` / `"llm.gemini"` / `"llm.vertex_gemini"` / `"llm.openrouter"` to `[a-z0-9_-]` forms (`"llm_anthropic"`, `"llm_openai"`, `"llm_gemini"`, `"llm_vertex_gemini"`, `"llm_openrouter"`), because merged `sentinel_core::ProviderId::new` rejects `.` and `Vault::get_secret` takes `&ProviderId`.
   - Document that `LlmGateway` has no mutable config hot-swap setter, so `sentinel-host`'s `llm.update_config` rebuilds `Arc<LlmGateway>` atomically (§4.5.2).
3. **Storage Amendments (`SPEC-0003` Amendment A3 — Pre-Flight; A2 is F-D3, R9. A3 carries SA-1, SA-7 and SA-9; SA-10 is not part of it):**
   - **SA-1 (`AnalyticalReader`, Hard Pre-Flight, shared with `SPEC-0014`):** lock-free in-memory DuckDB reader over immutable Parquet so `apps/desktop` and `sentinel-mcp` never contend on `analytical.duckdb`.
   - **SA-7 (`OhlcvProvenance`, Hard Pre-Flight):** provenance metadata passed to `write_raw_ohlcv` (§4.4.3). The binding definition is `SPEC-0003` A3: `OhlcvProvenance { source_provider, clock, captured_at }`, stored as `source_provider` and `captured_at_ns` next to A2's `known_at_ns`, with earliest-capture dedup on read.
   - **SA-9 (`ParquetWriter`, Hard Pre-Flight):** expose `sentinel_storage::ParquetWriter` (`SPEC-0003` A3: `from_config(&StorageConfig)` for the host, `new(parquet_root)` for tests) wrapping the existing content-addressed `persist_noclobber` Parquet partition writers as `write_raw_ohlcv`, `write_corporate_actions`, `write_macro_vintages`, `write_extracted_kpis` and `write_immutable_snapshot` (the `SPEC-0003` A3 names) without opening `analytical.duckdb`, guaranteeing zero DuckDB file-lock conflicts and zero Windows rename hazards.
   - **SA-10 (`migrations/NNNN_llm_audit.sql`, Soft Pre-Flight):** SQLite table `llm_audit` + `StateStore::append_llm_audit(&LlmAuditRecord)` + `StateStore::llm_spend_micro_usd_since(role_prefix, since)` for persistent `HostUsageSink` audit & daily spend ceilings (soft: `SPEC-0026` falls back cleanly to `0600` JSONL `<data_root>/host/llm_audit.jsonl` with boot re-summing until `SA-10` merges). SA-10 is **not** part of `SPEC-0003` A3 and has no owning text yet. It is needed only by SPEC-0026 M2 (A2).
4. **Desktop Shell Supervisor & `HostDataHubBridge` (`SPEC-0006` Amendment A4, the desktop host bridge):**
   - **Merge order (binding):** `SPEC-0025` desktop hunks (they carry the CS-4 changes and define `attach_identity_port`) → the `SPEC-0006` A4 identity step (calls `attach_identity_port` exactly once). *(R9, 2026-12-08: `SPEC-0006` A3 is F-D3, and `SPEC-0025` applies the CS-4 changes in its own desktop hunks; no `SPEC-0006` amendment carries CS-4.)* The follow-up is sequenced after both `SPEC-0025` and `SPEC-0026`; it consumes `attach_identity_port` and never defines it, so no cycle exists.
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
   - `SPEC-0026` satisfies all 7 `SPEC-0025` §4.6 obligations in §4.4.2 when `sentinel_has_rosetta` is active; desktop `attach_identity_port` wiring is routed to `SPEC-0006` Amendment A4 (item 4 above), which merges after the `SPEC-0025` desktop hunks (they carry the CS-4 changes; R9).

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
# encoding="utf-8" + the 3 desktop targets, exactly as tools/check_deps.py does
# (a cp1252 Windows locale cannot decode cargo metadata; mobile-only edges must not cause false positives).
# Erratum (M1.1, §0.3 BUILD_ONLY_EXEMPT_EDGES rule): `cargo metadata` unifies features across
# the normal and build graphs, so it reports rustls -> aws-lc-rs as a normal edge although only
# the build-only DuckDB download edge (libduckdb-sys -build-> ureq -> rustls) enables that
# feature. The banned crates are checked on Cargo's resolver-aware normal graph instead.
TARGETS = ("x86_64-pc-windows-msvc", "x86_64-unknown-linux-gnu", "aarch64-apple-darwin")
banned = {"tauri", "axum", "aws-lc-rs", "webpki-roots"}
for triple in TARGETS:
    out = subprocess.check_output(
        ["cargo", "tree", "-p", "sentinel-host", "-e", "normal", "--target", triple,
         "--prefix", "none", "--format", "{p}"], text=True, encoding="utf-8")
    found = sorted({line.split()[0] for line in out.splitlines() if line.strip()} & banned)
    assert not found, f"HOST_TREE_BANNED:{triple}:{found}"
cmd = ["cargo", "metadata", "--format-version", "1"]
for triple in TARGETS:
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
found = sorted({names[i] for i in seen if names[i] in {"tauri", "axum"}})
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

> **Amendment A2 pointer (2026-12-09):** M1 (M1.0, M1.1 and M1-R) is accepted against §0.7 (and §0.8 for its budgets). The list below is the acceptance list for M2, and for any criterion §0.7 does not replace.

Every criterion MUST evaluate unambiguously to PASS or FAIL:

- [ ] **Rule S1 & Dependency Isolation:**
  - `python3 tools/check_deps.py --self-test` exits `0` and prints `CHECK_DEPS_SELF_TEST_OK <N+4> cases`, including the four `sentinel-host` cases *(errata 2026-12-09, PR #68: `N+4` cases, where `N` is the count on `main` at branch time, appended after the existing cases; 33 on `main` @ `441e81f`, so 37)*.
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

- **Q1 — Closed Workspace Map ADR (`/AGENTS.md` §2):** Placing the composition host binary at `crates/sentinel-host/` mirrors `crates/sentinel-mcp/` (`SPEC-0014`) rather than introducing a second top-level `apps/host/` directory. *Recommendation:* approve `crates/sentinel-host/` in `/AGENTS.md` §2. **Decided (owner, 2026-12-09): approved through ADR-0001 (`ACCEPTED`).** The Tech Lead applies the `/AGENTS.md` §2 line and `crates/sentinel-host/AGENTS.md` in a separate governance PR.
- **Q2 — `ProviderId` vs `SPEC-0012` Vault Key Prefix (§4.8 item 2):** `ProviderId` currently rejects dots (`.`), while `SPEC-0012` uses `"llm.anthropic"`. *Recommendation:* amend `SPEC-0012` manifests & §4.4 to `"llm_anthropic"` / `"llm_openai"` / `"llm_gemini"` / `"llm_vertex_gemini"` / `"llm_openrouter"` so `sentinel_core::ProviderId` stays unchanged.
- **Q3 — Windows Named Pipe DACL Hardening under `unsafe_code = "deny"`:** On Windows, `tokio::net::windows::named_pipe::ServerOptions` exposes `first_pipe_instance(true)` and `reject_remote_clients(true)` safely, while custom Win32 `SECURITY_ATTRIBUTES` DACL binding is `unsafe`. *Decision applied for v1:* ship v1 100% safe using `--mode supervised` only on Windows + `first_pipe_instance(true)` + `reject_remote_clients(true)` + mandatory 256-bit mutual HMAC-SHA256 handshake; revisit Windows daemon mode / owner-only DACL only if a small audited safe wrapper crate is approved in `deny.toml`.
- **Q4 — Default Host Daily LLM Spend Ceilings:** Proposed defaults are `$25.00/day` host-wide and `$5.00/day` for `ClientRole::Squant` (`sq.ai`), user-configurable in `host.toml` and persisted across restarts. *Recommendation:* accept.
