# SPEC-0031: Official Economic Release Calendars — Bitemporal Schedule Ingestion (BR/US) for ECAL, Revision Markers & Authorized-Consensus Surprise Rule

- **Spec ID:** `SPEC-0031`
- **Status:** `Draft`
- **Execution Wave:** `Wave 4 side lane (providers) — branched from main after SPEC-0028 M1–M3 land; path-disjoint from SPEC-0021 (ECAL panel), SPEC-0028 (BCB/IBGE parsers) and the BR rates Spec`
- **Model Routing (Implementer):** `Claude Opus 5.5 (high effort)` *(alternate: `Antigravity Gemini 4 Neon`)*
- **Model Routing (Reviewer):** `Antigravity Gemini 4 Neon (clean context, PR diff)` *(alternate: `Claude Opus 5.5 (high effort)`, clean context, never the implementing session)*.
- **Depends On:** `SPEC-0002` *(frozen `ProviderId`, `SeriesId`, `VintageId`, `MacroObservation`, `FreshnessBadge`, `CoreError`, jiff time types)*, `SPEC-0004` *(`HttpGateway`, `GatewayRequest`, `RateLimiter`, crate-local `SecretString`, `official::clock::Clock`, `ScriptedTransport`; its A3 first-capture rule)*, and `SPEC-0028` **M1–M3** *(M1 provider policy; M2 read-only §4.5.3 `IbgeRelease`, `IBGE_RELEASE_PRODUCTS` and `sentinel_core::calendar`; M3 fixture provenance; PF-1)*. **Soft / contract-only:** `SPEC-0021` *(future ECAL consumer of the §4.6 Arrow contract; nothing in SPEC-0021 is implemented here)*.
- **Target Subsystem(s):** `crates/sentinel-core` *(new pure calendar module)*, `crates/sentinel-providers` *(new official calendar source adapters)*
- **Branch / Worktree Convention:** `feat/spec-0031-official-economic-calendars`
- **Architectural References:** `/AGENTS.md` (S1–S6, D1–D5), `crates/sentinel-core/AGENTS.md`, `crates/sentinel-providers/AGENTS.md`, `specs/SPEC-0004-providers-base-and-brapi.md` *(A3)*, `specs/SPEC-0006-datahub-and-arrow-ipc.md`, `specs/SPEC-0021-market-monitors-pack.md` *(`ECAL` is a linked neighbour, `cb.calendar` dataset)*, `docs/research/2026-12-07-personalbb-port-audit.md` *(P-40, P-05, P-16, §6, §7)*

> **Note (2026-12-09, vertical slice 3 PR1 — lean subset with storage).** Per the approved slice brief (TECHLEAD 2026-12-09), this PR implements a lean subset of this Spec ahead of its full delivery and adds the storage and wire pieces §3 defers:
> - **Core (`sentinel_core::econ_calendar`).** §4.2 `TzName`, `ScheduledFor` (+ `validate`, `sort_instant`), `SchedulePrecision`; the §4.3 row types (`ReleaseEventKey`, `ReleaseEventContent`, `ReleaseEventVersion`, `ReleaseStatus`, `ChangeKind`, `CalendarScope`, `ReferencePeriod`); `CalendarRegion` re-exports `macro_catalog::MacroRegion`; §4.5 `display_state`, `revision_marker` and the shared rule `count_revisions`; §4.6.1 `econ_calendar_arrow_schema` (frozen order, unchanged) and `to_record_batch`; §4.7.1 IBGE key: `ibge_key_material` (frozen bytes) + `ibge_event_id`. Core has no `sha2` (§4.1), so the caller hashes; `ReleaseEventContent::canonical_bytes` is the frozen content encoding the content hash is taken over. Not in this slice: `diff_snapshot` (§4.4), surprise (§4.6), freshness, `select_calendar_as_of` (storage reads instead) and every §4.7 adapter.
> - **Storage (amends §3 "no persistence").** Dataset `<root>/econ_calendar/provider=<id>/<sha256>.parquet`: the §4.6.1 columns in frozen order, then `content_sha256` (SHA-256 of `canonical_bytes`), `ingested_at`, `row_sha256` (`econ_calendar_stored_schema`). Append-only through `ParquetWriter::write_econ_calendar`; writer-side `econ_calendar_heads(provider, scope)` (no DuckDB); reader `AnalyticalStore::query_econ_calendar_arrow(from, to, regions, as_of)`: `known_at <= as_of` before the latest-version `QUALIFY`, then the window/region filter, §4.2 order. Versioning is lean: a new version only when `(event_id, content_sha256)` differs from the stored head; absence is never cancellation, and `Rescheduled`/`Withdrawn` markers are not produced yet.
> - **Wire.** SHP1 op string `provider.trigger_macro_sync` with `MacroSyncReq { dataset: "macro_series"|"econ_calendar", region: "BR"|"US", force }` (`deny_unknown_fields`, closed values, Desktop role only via `authorize_trigger_macro_sync`); the `ControlOp` variant lands with the host dispatch arm (PR2).

---

## 1. Goal

`ECAL` (registered as `Planned` in `sentinel_core::registry`) has no data source: `SPEC-0004` A3 explicitly deferred the IBGE release calendar, `SPEC-0021` only *links* to `ECAL`, and audit item P-40 requires that only official or BYOK-licensed calendars be used. This Spec delivers the **data layer only**: (a) a pure, bitemporal `sentinel_core::econ_calendar` model that keeps four time axes apart — `scheduled_for` (with explicit precision: UTC instant, zoned wall time with DST-checked offset, or date-only window), `publication_observed_by` (the first capture showing the release was already available), `known_at` (when Sentinel learned the calendar fact) and `vintage_id` (an immutable version of the event); (b) deterministic rules for rescheduling, explicit cancellation, withdrawal, partial snapshots, revision markers and a **fail-closed surprise rule** that only fires with an authorized consensus captured strictly before release; (c) an offline-tested mapper for SPEC-0028 M2's IBGE releases and three official schedule adapters (BEA iCalendar, BLS iCalendar disabled by default, FRED per-release dates) plus a human-curated official-file loader (Copom, FOMC). When complete, synthetic fixtures prove every rule, zero network calls happen in tests, and the follow-up ECAL panel can consume a frozen Arrow contract without touching any parser.

---

## 2. Scope & Ownership Boundary

The implementing agent is authorized to create or modify **ONLY** the paths below, inside an isolated Git Worktree on `feat/spec-0031-official-economic-calendars`.

### Authorized Paths (Closed List)
- `crates/sentinel-core/src/econ_calendar/**` *(new pure module: `mod.rs`, `schedule.rs`, `event.rs`, `snapshot.rs`, `pit.rs`, `revision.rs`, `surprise.rs`, `freshness.rs`, `arrow.rs`)*
- `crates/sentinel-core/src/lib.rs` — **exactly one added line** `pub mod econ_calendar;` (no re-exports, no other hunk)
- `crates/sentinel-core/tests/econ_calendar_*.rs`
- `crates/sentinel-providers/src/official/econ_calendar/**` *(new: `mod.rs`, `source.rs`, `stamp.rs`, `ics.rs`, `ibge_calendar.rs` (pure SPEC-0028 mapper), `bea_ics/{mod.rs,provider.toml}`, `bls_ics/{mod.rs,provider.toml}`, `fred_release_dates/{mod.rs,provider.toml}`, `curated/mod.rs`)*
- `crates/sentinel-providers/src/official/mod.rs` — **exactly one added line** `pub mod econ_calendar;`
- `crates/sentinel-providers/tests/econ_calendar_*.rs`
- `crates/sentinel-providers/tests/fixtures/econ_calendar/**` *(synthetic fixtures only, §4.8)*
- `crates/sentinel-providers/benches/econ_calendar_bench.rs`
- `crates/sentinel-providers/src/policy/providers.toml` and `crates/sentinel-providers/tests/fixtures/FIXTURES.toml` — only the SPEC-0031 rows specified in §4.8.
- `crates/sentinel-providers/Cargo.toml` — **exactly one added `[[bench]]` stanza** (`name = "econ_calendar_bench"`, `harness = false`); zero dependency, feature or version edits

### Explicitly Reserved (owned by other Specs; DO NOT CREATE OR MODIFY)
- `crates/sentinel-providers/src/official/bcb/**` *(SPEC-0004 / SPEC-0028 parsers)*
- `crates/sentinel-providers/src/official/fred_alfred/**`, `crates/sentinel-providers/src/official/b3_cotahist/**` *(incl. `calendar.rs`: B3 sessions belong to the rates/calendar Specs)*
- `crates/sentinel-providers/src/{http,rate_limit,registry}/**`, `crates/sentinel-providers/src/{lib.rs,manifest.rs,error.rs}`, `crates/sentinel-providers/build.rs`, `crates/sentinel-providers/tests/{wiring.rs,common/**}`
- `crates/sentinel-core/src/{bitemporal.rs,provider.rs,datahub.rs,freshness.rs,registry.rs,commands.rs}`, `crates/sentinel-core/sentinel-cmd-macro/**` *(no new `DataHubTopic`, no `ProviderOutput` variant, no command-status promotion)*
- `apps/desktop/**`, `widgets/**`, `crates/sentinel-storage/**`, `crates/sentinel-host/**`, `crates/sentinel-squant/**`

### Shared Serialization Points (rebase and re-apply, never hand-merge)
- Coordinate the §4.8 policy and provenance additions with the SPEC-0028 owner and land each row with its associated manifest or fixture.
- `crates/sentinel-core/src/lib.rs` and `crates/sentinel-providers/src/official/mod.rs`: one-line `pub mod` hunks that SPEC-0025/0026/0028 may also touch. On conflict, rebase and re-add the single line.

### Protected / Read-Only Paths
- `crates/sentinel-providers/src/official/ibge/**` and `crates/sentinel-core/src/calendar/**` *(SPEC-0028 owns the IBGE parser and the ANBIMA/exchange-calendar contracts)*
- `/AGENTS.md`, `/CLAUDE.md`, `crates/*/AGENTS.md`, `apps/*/AGENTS.md`
- `Cargo.toml` (root), `Cargo.lock`, `deny.toml`, `rust-toolchain.toml`, `tools/**`, `.github/**`
- `docs/**` (incl. `docs/architecture/**`, `docs/progress.*`, `docs/ledger.json`, `docs/history.jsonl`)
- `specs/**` (except status updates by Architect/Human), `.sentinel/**`

---

## 3. Out of Scope

- **The ECAL panel / any UI** (SPEC-0021 follow-up or a dedicated ECAL widget Spec), the P-40 port of `ecocal-core.ts`, and any `#[sentinel_cmd]` status promotion of `ECAL`.
- **DataHub topics, IPC commands, host wiring and persistence:** no new `DataHubTopic`, no `tauri-specta` command, no `sentinel-host` orchestration (SPEC-0026), no DuckDB/Parquet/SQLite tables (a later SPEC-0003 storage amendment). This Spec stops at pure types, pure functions, adapters and their offline tests.
- **Consensus/forecast ingestion of any kind.** No consensus API is promised or implemented. No scraping of TradingView, ForexFactory, Investing.com, Yahoo or any other unofficial or paid calendar (audit P-65); no paid data collected for fixtures.
- **The IBGE calendar API and BCB/IBGE observation parsers** (SGS, Olinda, SIDRA, Focus): owned by SPEC-0004/SPEC-0028. This Spec never parses an observation value; it consumes `MacroObservation` and typed `IbgeRelease` values built elsewhere.
- **Rates and market calendars:** ANBIMA business days (DU), B3 trading sessions, exchange trading hours, holiday tables, CDI/DI1 day counts (BR rates Spec; P-03).
- **News and statement content:** press-release text, Copom/FOMC statements, minutes text, speeches (news-provider Spec; `SPEC-0021` `news.*`). Calendar rows carry schedule metadata only.
- **Global (non-BR/US) calendars**, ECB/SDMX calendars, Census Bureau HTML calendar (§4.7.5), BCB "site" JSON endpoints.
- **Any code or text from FinceptTerminal** (AGPL-3.0; audit §6). Implementation uses the official documentation cited in §4.7. PersonalBB BLS/BEA adapters flagged as Fincept-derived in the audit are excluded.

---

## 4. Contracts & Types

### 4.0 Pre-Flight (blocking unless marked soft)

| ID | Check | Owner | Outcome if it fails |
|---|---|---|---|
| **PF-1** | SPEC-0028 M1–M3 are merged with the policy, fixture, typed IBGE and read-only core calendar contracts. Record the merged commits and public paths and fields of `IbgeRelease` and `IBGE_RELEASE_PRODUCTS`. | Architect | Defer implementation until both contracts land. Request changes to the upstream contract via X-31-01. |
| **PF-2** *(live only)* | X-31-02 adds a per-request streaming byte cap to the shared gateway. SPEC-0028 §4.2.4 limits concurrent requests; the byte cap is a separate requirement. | Architect | Keep all live wiring disabled. Scripted offline tests still run. |
| **PF-3** | Human license / terms review for each source (§4.7). No source is assumed redistributable: every new manifest ships `commercial_redistribution_allowed = false`. | Human | Block live execution for the source until its verified terms URL and review date are recorded and relevant terms fields are resolved. |
| **PF-4** *(soft)* | BLS access policy for automated clients: `bls.ics` and `hlpical.htm` returned HTTP 403 to an automated probe on 2026-12-07. | Human | `bls_ics` live execution also requires resolving PF-4. It ships `enabled_by_default = false`; it is never enabled by User-Agent spoofing or by bypassing a block. |
| **PF-5** *(soft)* | Which FRED `release_id`s are relevant to ECAL. No release id is hard-coded by this Spec (SPEC-0021 §4.2 also says "verify the release id at implementation"). | Architect | The `fred_release_dates` allow-list ships empty and the adapter does nothing until it is configured. |

### 4.1 Core module layout & invariants (`sentinel_core::econ_calendar`)

- Pure, deterministic, `std` + existing core dependencies only (`jiff`, `serde`, `thiserror`, `arrow-array`, `arrow-schema`). **No new dependency or `sha2`.** Providers own wall-time conversion and core validates the converted values, even if a timezone database is available in core.
- Every error uses a `CoreError` variant that exists in the workspace: validation failures use `CoreError::identifier(kind, reason)` (`InvalidIdentifier`), and Arrow batch building uses `CoreError::Arrow`. No new `CoreError` variant is added (`error.rs` is not in §2).
- All public enums are `#[non_exhaustive]`. No `.unwrap()`, `.expect()`, `println!`, `dbg!` in non-test code (S2, S5).

### 4.2 Schedule precision (`schedule.rs`)

```rust
/// Validated IANA zone name ("America/Sao_Paulo", "America/New_York", "UTC").
/// 1..=64 bytes of [A-Za-z0-9/_+-]; core stores it, never resolves it.
pub struct TzName(String);

#[non_exhaustive]
pub enum ScheduledFor {
    /// The source states an absolute instant (e.g. iCalendar `DTSTART:20270115T133000Z`).
    UtcInstant { at: jiff::Timestamp },
    /// The source states a civil wall time in a named zone; `at` and `utc_offset_seconds`
    /// were computed by the adapter with the bundled tzdb and `Disambiguation::Reject`.
    ZonedWallTime { local: jiff::civil::DateTime, tz: TzName, at: jiff::Timestamp, utc_offset_seconds: i32, precision: SchedulePrecision },
    /// The source states only a day. `[window_start, window_end)` is that civil day in `tz`.
    DateOnly { date: jiff::civil::Date, tz: TzName, window_start: jiff::Timestamp, window_end: jiff::Timestamp },
}

#[non_exhaustive]
pub enum SchedulePrecision { Instant, Minute, Day }
```

Invariants (checked by `ScheduledFor::validate()`):
- `ZonedWallTime`: `at == local - utc_offset_seconds` exactly, `|utc_offset_seconds| <= 18 h`, and `precision` is `Instant` or `Minute`. `Day` belongs to `DateOnly`.
- `DateOnly`: `window_end > window_start` and `window_end - window_start ∈ {23 h, 24 h, 25 h}` (a DST transition day is 23 h or 25 h long; anything else is rejected).
- `ScheduledFor::sort_instant()` = `at` or `window_start`. Total order for display: `(sort_instant, precision rank Day < Minute < Instant, event key)`, so date-only rows ("time TBA") lead their day.
- **Adapter rules (providers, §4.7):** a nonexistent local time (spring-forward gap) or an ambiguous one (fall-back fold) is **rejected as a row error**, never guessed. A floating local time (no `Z`, no `TZID`, no source-declared zone) is rejected. Equal wall times in summer and winter produce **different** UTC instants (e.g. 08:30 New York → `12:30Z` under EDT, `13:30Z` under EST).

### 4.3 Events, statuses and versions (`event.rs`)

```rust
#[non_exhaustive] pub enum CalendarRegion { Br, Us }
#[non_exhaustive] pub enum ReleaseKind { IndicatorRelease, PolicyDecision, PolicyMinutes, Other }
#[non_exhaustive] pub enum KeyStrength { SourceStable, Derived }

pub struct ReleaseEventKey {
    pub source_provider: ProviderId,
    pub scope: CalendarScope,
    pub source_event_id: String,   // 1..=128 bytes, no whitespace/control chars
    pub strength: KeyStrength,     // SourceStable: iCalendar `UID`, curated `id`;
                                   // Derived: FRED per-release date and IBGE product/reference/schedule
}

pub struct ReferencePeriod { pub start: jiff::civil::Date, pub end: jiff::civil::Date } // inclusive, start <= end

#[non_exhaustive]
pub enum ReleaseStatus {
    Scheduled,
    /// The source marks the date provisional (e.g. FOMC: "tentative until confirmed").
    Tentative,
    /// Only with explicit evidence; absence is never cancellation.
    Cancelled { evidence: CancellationEvidence },
}
#[non_exhaustive] pub enum CancellationEvidence { IcsStatusCancelled, CuratedEntry }

pub struct ReleaseEventContent {          // PartialEq: equality drives versioning
    pub region: CalendarRegion,
    pub authority: String,                // 1..=32 bytes, e.g. "IBGE", "BEA", "BLS", "FRB", "BCB"
    pub kind: ReleaseKind,
    pub title: String,                    // 1..=256 bytes, trimmed, no control chars
    pub reference_period: Option<ReferencePeriod>,
    pub scheduled_for: ScheduledFor,
    pub status: ReleaseStatus,
    pub series_links: Vec<SeriesId>,      // 0..=16, sorted, deduplicated
    pub source_sequence: Option<u32>,     // iCalendar SEQUENCE
}

#[non_exhaustive] pub enum CalendarKnownAtBasis { FirstCapture }

pub struct ReleaseEventVersion {          // immutable once built
    pub key: ReleaseEventKey,
    pub content: ReleaseEventContent,
    pub known_at: jiff::Timestamp,        // instant Sentinel first held this version
    pub change: ChangeKind,             // computed independently of observed content
    pub known_at_basis: CalendarKnownAtBasis,
    pub vintage_id: VintageId,            // stamped in providers (§4.7.0)
    pub snapshot_id: VintageId,           // snapshot that introduced this version
}
```

- **`known_at` is always the first-capture instant from an injectable `Clock`** (SPEC-0004 A3; audit P-16 `known_at_basis = fetch`). It is never the source's `DTSTAMP`, `retrieved_on`, `realtime_start` or the caller's `as_of`. As a result, a calendar queried `as_of` before its first capture is empty (accepted and documented, as in SPEC-0004 A3).
- **`publication_observed_by` is derived outside the stored schedule row.** No source in §4.7 states that a release actually happened: a past `scheduled_for` proves nothing (for example, the BLS October 2025 schedule page warned that, due to the lapse in government services, release dates were subject to change; known via search-result excerpt, see References). Publication evidence is derived in §4.5.
- `series_links` is filled only from a source-declared link or a caller-supplied mapping. No adapter invents a link between an IBGE product or FRED release and a SIDRA/SGS series.

### 4.4 Snapshots, partial coverage and versioning (`snapshot.rs`)

```rust
pub struct CoverageWindow { pub start: jiff::Timestamp, pub end: jiff::Timestamp } // [start, end)
pub struct CalendarScope(String); // stable within a source, 1..=64 ASCII bytes in [a-z0-9_:-]
#[non_exhaustive] pub enum CaptureHealth { Usable, Degraded }

#[non_exhaustive]
pub enum PartialReason {
    PageCap, PageFetchFailed { page: u32 }, RejectedRows { count: u32 },
    ByteCap, EventCap, StaleSequenceOnly, MassWithdrawalGuard, SourceDeclaredPartial,
}
#[non_exhaustive] pub enum Completeness { Complete, Partial(PartialReason) }

pub struct CalendarSnapshotMeta {
    pub snapshot_id: VintageId,
    pub source_provider: ProviderId,
    pub scope: CalendarScope,
    pub captured_at: jiff::Timestamp,
    pub capture_health: CaptureHealth,
    pub coverage: CoverageWindow,
    pub completeness: Completeness,
    pub event_count: u32,
}
pub struct ObservedEvent { pub key: ReleaseEventKey, pub content: ReleaseEventContent }
pub struct CalendarSnapshot { pub meta: CalendarSnapshotMeta, pub events: Vec<ObservedEvent> }

#[non_exhaustive]
pub enum ChangeKind { Added, Changed, Rescheduled { previous: ScheduledFor }, Cancelled, Withdrawn }
pub struct VersionDraft { pub key: ReleaseEventKey, pub content: ReleaseEventContent, pub change: ChangeKind }
pub struct SnapshotDiff { pub drafts: Vec<VersionDraft>, pub unchanged: u32, pub ignored_stale_sequence: u32,
                          pub effective_completeness: Completeness, pub effective_health: CaptureHealth }

/// Pure. Compare only keys in the snapshot's (source_provider, scope) pair.
pub fn diff_snapshot(latest: &[&ReleaseEventVersion], snap: &CalendarSnapshot) -> Result<SnapshotDiff, CoreError>;
```

Validate that every row key belongs to the snapshot's `(source_provider, scope)` pair. Filter `latest` to that pair before applying any rule. Other scopes contribute neither withdrawals nor counts to the withdrawal guard.

Rules (each one has a test in §7):
1. **Run-length, no duplicate vintages (P-16):** an incoming event whose `content` equals the latest non-withdrawn version's observed content produces no draft (`unchanged += 1`), regardless of the stored change marker. A row returning after withdrawal creates a new `Added` version. Re-capturing an identical calendar creates **zero** new versions.
2. **Stale sequence:** if both carry `source_sequence` and incoming `<` latest, the row is ignored (`ignored_stale_sequence += 1`).
3. **Reschedule:** a changed schedule for the same active `SourceStable` key creates `change = Rescheduled { previous: <latest scheduled_for> }` without changing observed content. Explicit cancellation takes precedence. A changed date for a Derived key adds a new key, and withdrawal of the prior key still requires rule 5.
4. **Cancellation** only from explicit evidence (`STATUS:CANCELLED`, curated `status = "cancelled"`). A withdrawal stores the prior observed content, with `ChangeKind::Withdrawn` as the terminal marker.
5. **Withdrawal** happens only when **all** of these hold: the key belongs to the snapshot scope; the effective completeness is `Complete`; the latest change is neither `Withdrawn` nor `Cancelled`; its schedule window (`at`, or `[window_start, window_end)`) lies entirely inside `snap.meta.coverage`; and its key is absent from `snap.events`.
6. **Partial snapshots** can add and change versions but **never withdraw**. A snapshot is downgraded to `Partial` by the adapter on any page error, page/byte/event cap, or rejected row, because a rejected row must not be read as an absence.
7. **Mass-withdrawal guard:** if rule 5 would withdraw more than `max(5, 20 %)` of the latest non-terminal versions inside the coverage, `effective_completeness` becomes `Partial(MassWithdrawalGuard)`, `effective_health` becomes `Degraded`, and nothing is withdrawn. Other snapshots inherit `effective_health` from the capture. This protects against a truncated feed or a layout change.
8. The order of `drafts` is deterministic: by `(sort_instant, key)`.

### 4.5 Point-in-time reads, publication evidence and revision markers (`pit.rs`, `revision.rs`)

```rust
pub struct CalendarQuery {
    pub as_of: jiff::Timestamp,                 // mandatory, no default (D3)
    pub window: CoverageWindow,                 // schedule window to show
    pub regions: Vec<CalendarRegion>,           // empty = all
    pub include_terminal: bool,                 // show Withdrawn/Cancelled rows
}
/// Latest version per key with known_at <= as_of (ties: later slice position wins,
/// mirroring `select_pit_series`), filtered by window overlap, sorted per §4.2.
pub fn select_calendar_as_of<'a>(v: &'a [ReleaseEventVersion], q: &CalendarQuery) -> Vec<&'a ReleaseEventVersion>;

#[non_exhaustive]
pub enum PublicationEvidence {
    /// Earliest visible non-preliminary vintage of a linked series for the event's
    /// reference period; the actual publication instant is at or before `observed_known_at`.
    FirstObservation { series_id: SeriesId, observed_known_at: jiff::Timestamp, vintage_id: VintageId },
}
#[non_exhaustive]
pub enum DisplayState { Upcoming, DueUnconfirmed, Released(PublicationEvidence), Tentative,
                        Rescheduled, Cancelled, Withdrawn }

pub struct ReleaseObservationLink {
    pub event: ReleaseEventKey, pub series_id: SeriesId,
    pub observation_date: jiff::civil::Date, pub known_at: jiff::Timestamp,
}
pub fn display_state(ev: &ReleaseEventVersion, link: Option<&ReleaseObservationLink>,
                     obs: &[MacroObservation], as_of: jiff::Timestamp) -> DisplayState;

#[non_exhaustive]
pub enum RevisionMarker { NotReleased, FirstPrint, Revised { revisions: u16, latest_known_at: jiff::Timestamp } }
pub fn revision_marker(obs: &[MacroObservation], series: &SeriesId, observation_date: jiff::civil::Date,
                       as_of: jiff::Timestamp) -> RevisionMarker;
```

- `display_state` precedence: terminal statuses (`Cancelled`, `Withdrawn`) first, then `Released` (evidence exists **and** `observed_known_at <= as_of`), then `Rescheduled` from the version change, then `Tentative` from the source, then `Upcoming` (schedule start `> as_of`), otherwise `DueUnconfirmed`. A past date alone never yields `Released`.
- Release visibility requires an explicit link naming this event, a canonical series in `series_links`, and an observation date, even when `reference_period` is absent. Require both event and link `known_at <= as_of`, and date containment when a period exists. Without a link, a new vintage for an unrelated period cannot establish publication.
- For a linked `(series_id, observation_date)` choose the non-preliminary vintage with the smallest `(known_at, vintage_id)` among those with `known_at <= as_of`. Ignore `realtime_end` for this first-print query so later revisions cannot hide it. If that earliest vintage predates the start of the event schedule, the link cannot establish publication for the event.
- Expose `publication_observed_by` as an upper bound backed by the linked vintage. Its source `known_at`, whether from an official time basis or a fetch basis, does not qualify as `ExactPublicationEvidence` by itself.
- `revision_marker` uses only vintages with `known_at <= as_of` for `(series, observation_date)`. It counts a revision only when `value.to_bits()` differs from the previous visible vintage's value, so an identical re-capture (SPEC-0004 stamps one per capture) is **not** a revision. Preliminary vintages (`is_preliminary`) before the first non-preliminary print are excluded. The input slice is never mutated (D3).

### 4.6 Surprise rule — authorized pre-release consensus only (`surprise.rs`)

```rust
pub struct UnitTag(String);                          // 1..=32 bytes, e.g. "pct_mom", "index", "thousands"
#[non_exhaustive]
pub enum ConsensusAuthorization {
    UserEntered,                                     // typed by the user (local, BYOK-equivalent)
    ByokLicensed { provider: ProviderId },           // user-licensed vendor; terms acknowledged
    OfficialSurvey { series_id: SeriesId },          // e.g. an official expectations survey series
}
pub struct ConsensusRecord {
    pub event: ReleaseEventKey, pub series_id: SeriesId, pub observation_date: jiff::civil::Date,
    pub value: f64, pub unit: UnitTag, pub dispersion: Option<f64>,
    pub known_at: jiff::Timestamp, pub authorization: ConsensusAuthorization,
}
pub struct ConsensusPolicy {                        // Default = deny everything (fail closed)
    pub allow_user_entered: bool,
    pub acknowledged_byok_providers: Vec<ProviderId>,
    pub allowed_official_surveys: Vec<SeriesId>,
    pub allowed_publication_providers: Vec<ProviderId>,
}
#[non_exhaustive]
pub enum SurpriseUnavailable { NoConsensus, UnauthorizedConsensus, EventMismatch, ConsensusNotPreRelease, ConsensusNotYetKnown,
                               PublicationTimeUnproven, NotReleased, NoActual, SeriesMismatch,
                               ReferencePeriodMismatch, UnitMismatch, NonFinite }
/// Evidence supplied by an authoritative source that states the actual publication instant.
pub struct ExactPublicationEvidence {
    pub event: ReleaseEventKey, pub series_id: SeriesId, pub observation_date: jiff::civil::Date,
    pub actual_vintage: VintageId, pub published_at: jiff::Timestamp,
    pub known_at: jiff::Timestamp, pub source_provider: ProviderId,
}
pub struct Surprise { pub actual: f64, pub consensus: f64, pub difference: f64, pub standardized: Option<f64>,
                      pub actual_vintage: VintageId, pub consensus_known_at: jiff::Timestamp,
                      pub authorization: ConsensusAuthorization }

pub fn compute_surprise(ev: &ReleaseEventVersion, link: Option<&ReleaseObservationLink>,
                        actual_unit: &UnitTag, obs: &[MacroObservation],
                        consensus: Option<&ConsensusRecord>, policy: &ConsensusPolicy,
                        publication: Option<&ExactPublicationEvidence>, as_of: jiff::Timestamp) -> Result<Surprise, SurpriseUnavailable>;
```

Ingestion stamps consensus `known_at` from Sentinel's injected clock on first capture, with that stamp preserved on replay. User-entered and vendor timestamps cannot backdate the capture. Evaluate the checks below in order and return the first applicable error.
1. Require a consensus authorized by policy, for `ev.key`, with `known_at <= as_of`. Return `NoConsensus`, `UnauthorizedConsensus`, `EventMismatch`, or `ConsensusNotYetKnown` in that order on failure.
2. Validate event visibility and the explicit link per §4.5 (`NotReleased` for a terminal, future-known, or unlinked event). Then require the same series (`SeriesMismatch`), observation date and reference period (`ReferencePeriodMismatch`), and an eligible first print under §4.5 (`NoActual`). Select that first print even after revision.
3. Require exact evidence from `allowed_publication_providers` matching event, series, observation date and vintage. Require `published_at <= actual.known_at` and `published_at <= publication.known_at <= as_of`. Any failure yields `PublicationTimeUnproven`. A schedule or an observation upper bound is insufficient.
4. Require `consensus.known_at < publication.published_at`; otherwise return `ConsensusNotPreRelease`.
5. Require matching units (`UnitMismatch`) and finite numeric inputs and outputs (`NonFinite`). Compute `standardized = difference / dispersion` only with positive dispersion from the same consensus record.

This Spec ships schedule adapters. Tests use synthetic consensus and exact publication evidence. A future ingestion spec can supply both contracts, with authoritative provenance for the release time and original capture timestamps.

### 4.6.1 ECAL row freshness & Arrow contract (`freshness.rs`, `arrow.rs`)

- `pub const CALENDAR_STALE_AFTER: Duration = 7 days;` `pub fn calendar_freshness(last_usable_capture: Option<Timestamp>, now: Timestamp) -> FreshnessBadge`: `None` → `Stale`; age `<= 7 d` → `DelayedEod` (`*`); otherwise `Stale`. Advance the last usable stamp on a successful fetch or typed/local import with valid input and zero fetch errors, rejects or caps. A valid `SourceDeclaredPartial` can be `Usable`. Only `SnapshotDiff.effective_health == Usable` advances that stamp. A degraded capture or mass-withdrawal guard leaves it intact. Completeness governs withdrawals separately (D5).
- `pub fn econ_calendar_arrow_schema() -> Schema` and `pub fn to_record_batch(rows: &[&ReleaseEventVersion]) -> Result<RecordBatch, CoreError>`. The field order is frozen for the ECAL follow-up:
  `event_id utf8`, `source_provider utf8`, `scope utf8`, `key_strength utf8`, `region utf8`, `authority utf8`, `kind utf8`, `title utf8`, `precision utf8`, `scheduled_utc timestamp[ns, UTC]` (instant or `window_start`), `window_end_utc timestamp[ns, UTC]?`, `local_wall utf8?`, `tz utf8?`, `utc_offset_seconds int32?`, `status utf8`, `change utf8`, `previous_scheduled_utc timestamp[ns, UTC]?`, `reference_start date32?`, `reference_end date32?`, `series_links list<utf8>`, `known_at timestamp[ns, UTC]`, `vintage_id utf8`, `snapshot_id utf8`.
- `event_id` is the ID within `(source_provider, scope)`. Literals: `source_stable`/`derived`; `br`/`us`; `indicator_release`/`policy_decision`/`policy_minutes`/`other`; `instant` (UTC or zoned seconds), `minute` (zoned source minute precision), `day` (date only); `scheduled`/`tentative`/`cancelled`; and `added`/`changed`/`rescheduled`/`cancelled`/`withdrawn`. A zoned input carries its source precision, either instant or minute. Only reschedules populate `previous_scheduled_utc`. A later ECAL consumer can use this schema. SPEC-0021's `cb.calendar` requires a separate explicit mapping.
- Batches above 1,000 rows travel as Arrow only (S3/D4). This Spec defines the schema; it does **not** add the IPC command or topic.

### 4.7 Source adapters (`crates/sentinel-providers/src/official/econ_calendar/`)

#### 4.7.0 Common contract (`source.rs`, `stamp.rs`, `ics.rs`)

```rust
pub struct ParsedCalendarPage {
    pub events: Vec<ObservedEvent>,
    pub rejected_rows: u32,
    pub partial_reason: Option<PartialReason>,
    pub attests_requested_window: bool,
}
pub trait CalendarSource: Send + Sync {
    fn provider_id(&self) -> &sentinel_core::ProviderId;
    fn scope(&self) -> &CalendarScope;
    fn plan(&self, window: CoverageWindow) -> Result<Vec<GatewayRequest>, ProviderError>; // <= MAX_PAGES
    fn parse_page(&self, page: &RawResponse, window: CoverageWindow)
        -> Result<ParsedCalendarPage, ProviderError>; // normalized rows, coverage/completeness evidence, rejections
}
/// ProviderPolicy is the read-only policy row published by SPEC-0028 M1 (public name fixed at PF-1).
pub struct CalendarFetchContext<'a> {
    pub policy: Option<&'a ProviderPolicy>,
    pub opt_in: Option<&'a OptInGrant>, // active grant supplied by its owning host/registry
}
pub async fn fetch_snapshot(src: &dyn CalendarSource, gw: &HttpGateway, clock: &dyn Clock,
                            window: CoverageWindow, auth: &CalendarFetchContext<'_>)
    -> Result<CalendarSnapshot, ProviderError>;
pub fn stamp(diff: SnapshotDiff, meta: &CalendarSnapshotMeta) -> Result<Vec<ReleaseEventVersion>, ProviderError>;
```

- `CalendarSource` is intentionally **not** `sentinel_core::DataProvider`: this Spec adds no `ProviderOutput` variant, so the core contract and every existing `match` stay unchanged.
- Before request planning, check that the SPEC-0028 policy row matches `src.provider_id()` and has a verified terms URL and review date with no unresolved terms fields. Missing or mismatched policy, `Prohibited` and unverified terms return `ProviderError::Policy` with a redacted reason. `ManualImport` returns `OptInRequired` for every network fetch. `OptInDownload` and any default-off source require a current grant for the same provider with `granted_at <= clock.now()`; otherwise return `OptInRequired { provider, fetch_mode }`. Policy and grant denials make zero transport calls.
- Tests supply synthetic policy/grants and a gateway over `ScriptedTransport`. This Spec tests the fetch function offline and leaves live host/registry wiring to the Architect. The live integration requires PF-2 / X-31-02, PF-3 and PF-4 for BLS. A live caller must obtain a fresh view of policy and the active grant from the host/registry for each fetch.
- The gateway applies rate limits, disables redirects and redacts diagnostics. Validate each page's length, parse into bounded normalized rows and discard the raw page before the next request. Stamp `captured_at` after the last received page. A failed later page preserves the validated prefix as `Partial(PageFetchFailed)` and `Degraded`; a failed first page returns `Err`. Every size, page and event cap marks the capture degraded and prevents `Complete`. Completion requires all planned pages and an explicit upstream coverage attestation matching the requested window.
- `snapshot_id` = `ecal:<provider_id>:<captured_at epoch nanoseconds>:<first 16 hex of SHA-256 over canonical scoped snapshot bytes>`. `vintage_id` = the same, with the hash taken over the canonical `(key, content, change)` encoding. Both are ≤ 128 bytes and built with the existing `sha2`.
- **X-31-02 (requested gateway amendment):** support an explicit per-request byte limit while streaming the body, with bounded allocations and no transport attempt until the policy and grant checks pass. This is shared infrastructure outside this Spec. Live enablement stays blocked by PF-2 until it lands.
- **Hard bounds** (`pub const`): `MAX_PAGES = 64`, `MAX_RESPONSE_BYTES = 4 MiB` per page, `MAX_EVENTS_PER_SNAPSHOT = 20_000`, `MAX_ICS_UNFOLDED_LINE = 8 KiB`, `MAX_TITLE_BYTES = 256`. Reaching a bound yields `Partial(<cap>)`, never silent truncation into a `Complete` snapshot.
- `ics.rs` is a **minimal RFC 5545 subset**, std-only, with no new crate. It supports: CRLF/LF line unfolding; `BEGIN/END:VEVENT`; `UID`; `SUMMARY` (unescaping `\\ \, \; \n`); `SEQUENCE`; `STATUS`; and `DTSTART` in four forms: `...Z` and `;VALUE=DATE-TIME:...Z` (→ `UtcInstant`), `;TZID=<IANA>:...` (→ `ZonedWallTime`, Reject disambiguation), and `;VALUE=DATE:YYYYMMDD` (→ `DateOnly` in the source-declared zone). It rejects at row level: `RRULE`/`RDATE`/`RECURRENCE-ID` (recurrences), floating times and unknown `TZID`. For duplicate UIDs keep the greatest sequence, or reject that UID if its greatest sequence has conflicting payloads. A valid `X-WR-TIMEZONE` can declare the zone for date-only values. Any rejected row → `Partial(RejectedRows)`. A source-specific marker property `X-SENTINEL-SYNTHETIC` is accepted and ignored (fixtures only).
- Strings are trimmed, control characters are rejected, and titles longer than 256 bytes are rejected (never truncated). Non-UTF-8 input is a `ProviderError` (malformed payload).

#### 4.7.1 IBGE releases from SPEC-0028 M2 (`ibge_calendar.rs`, BR)

- `from_ibge_releases(rows: &[IbgeRelease], captured_at: Timestamp, window: CoverageWindow) -> Result<CalendarSnapshot, ProviderError>` maps typed inputs from SPEC-0028 section 4.5.3. The upstream adapter owns the request, pagination, UTC decoding, rate limit and `ibge` manifest. The mapper performs zero I/O.
- Use `product` as title, `CalendarRegion::Br` and authority `IBGE`. For the approved SPEC-0028 §4.5.3 contract, map `released_at` unchanged only when the upstream instant resolves to 09:00 or later in `America/Sao_Paulo`. An earlier local value is the upstream conservative D3 timestamp, not a schedule time. Omit that row, include it in `Partial(RejectedRows { count })`, and mark the capture `Degraded` until X-31-01 exposes its original date and precision. Once available, map a date-only event to `ScheduledFor::DateOnly` from its original civil date. Neither form proves actual publication. Use `ReleaseKind::Other` while category metadata is unavailable. Use scope `feed`. Use `IBGE_RELEASE_PRODUCTS` to identify documented products. An unknown product remains an unlinked `Other`. Reject a supplied month outside 1–12. Canonical `SeriesId` links require explicit mapping. `ref_start` participates in key derivation. Keep `reference_period = None` while its end is unknown.
- Derive the key as `ibge:<first 32 hex of SHA-256>` over the length-prefixed UTF-8 product, signed big-endian reference year, month byte (zero when absent) and canonical UTC release timestamp (including fractional seconds if present). Equal key and content within a snapshot collapse. Changing the schedule yields a new Derived key.
- The typed input does not attest coverage or absence. Use `Partial(SourceDeclaredPartial)` for a valid capture and `Partial(RejectedRows { count })` for any omitted invalid or imprecise row. Emit valid additions and preserve absent prior rows. Read the existing `sentinel_core::calendar` contract only for optional ANBIMA or exchange-session context when a caller names the applicable calendar. Economic release times never shift to a business day or session.
- **X-31-01 (requested amendment to SPEC-0028):** expose the source-stable event ID, category, reference-period end, explicit status, coverage completeness, and original printed date and schedule precision independent of the D3 fallback timestamp when verified. If an upstream source distinguishes scheduled time from verified actual publication, expose the distinction with provenance. Until an approved amendment lands, use the conservative mapping above and leave SPEC-0028-owned paths untouched.

#### 4.7.2 BEA release-schedule iCalendar (`bea_ics/`, US)

- **Endpoint (verified 2026-12-07, HTTP 200, `text/plain`, 169 `VEVENT`s):** `GET https://www.bea.gov/news/schedule/ics/online-calendar-subscription.ics`, linked from `https://www.bea.gov/news/schedule`. Observed properties: `UID`, `SUMMARY`, `DTSTART` in both `...Z` and `;VALUE=DATE-TIME:...Z` forms, `DURATION`, `DTSTAMP`, `SEQUENCE` (values 0–2 seen), and calendar-level `X-WR-TIMEZONE:America/New_York`. No `STATUS` line was observed. Disappearance from this partial feed does not establish cancellation or withdrawal.
- `DTSTAMP` is kept out of `known_at` (§4.3). Use scope `feed`. Without an explicit exhaustive covered window, return `Partial(SourceDeclaredPartial)`. Filter results by the requested schedule window without using it as evidence of completeness.
- Manifest: `id = "bea_ics"`, `region = "US"`, `asset_classes = ["MAC"]`, `protocols = ["rest"]`, `pit_vintages = false`, `byok_required = false`, `commercial_redistribution_allowed = false`, `rate_limit = sequential_burst_one, 1 per 60 s`. No published rate limit was found; the conservative pacing is an Architect choice, not a vendor statement.

#### 4.7.3 BLS release-calendar iCalendar (`bls_ics/`, US) — disabled by default (PF-4)

- **Documented URL:** `https://www.bls.gov/schedule/news_release/bls.ics`. The BLS help page `https://www.bls.gov/help/hlpical.htm` describes the subscription and a tentative weekly update; it is cited through search results because the page itself answered **HTTP 403** to an automated probe. **Reachability from an automated client is unverified.**
- Same `ics.rs` parser, scope and coverage rule as BEA. The source zone for `VALUE=DATE` and `TZID`-less forms is `America/New_York` only if the feed declares it; otherwise those rows are rejected.
- `pub const ENABLED_BY_DEFAULT: bool = false;` Only a synthetic fixture is tested. Manifest as §4.7.2 with `id = "bls_ics"`.

#### 4.7.4 FRED per-release dates (`fred_release_dates/`, US)

> **Note (2026-12-09, vertical slice 3 PR4 — lean FRED release dates in host).** Per the approved slice brief (§7.6, §8), vertical slice 3 PR4 implements a lean `FredAlfred::fetch_release_dates(release_id, from, to)` method on the existing `fred_alfred` connector (reusing its BYOK `SecretString` key, 120 req/60 s limiter, and `include_release_dates_with_no_data=true` with `[from, to]` windowing and client-side filtering) rather than introducing a separate `fred_release_dates` manifest/adapter yet. The PF-5 closed release-id list is pinned in `sentinel_core::macro_catalog::FRED_CALENDAR_RELEASES` (`10` Consumer Price Index, `50` Employment Situation, `53` Gross Domestic Product, `54` Personal Income and Outlays, `18` H.15 Selected Interest Rates, `9` Advance Monthly Sales for Retail and Food Services, `101` FOMC Press Release — all seven and all eight US catalog `series/release` links verified against `api.stlouisfed.org` on 2026-12-09). Host `macro_sync::calendar::run_us` maps each date to `DateOnly` in `America/New_York`, scope `release:<id>`, derived key `<id>:<YYYY-MM-DD>`, `known_at = captured_at` (`FirstCapture`), and appends changed/added versions under `econ_calendar/provider=fred_alfred/`.

- **Endpoint (documented, verified 2026-12-07):** `GET https://api.stlouisfed.org/fred/release/dates` — docs `https://fred.stlouisfed.org/docs/api/fred/release_dates.html`. Parameters used: `api_key` (BYOK, crate-local `SecretString`, redacted), `release_id` (required), `file_type=json`, `limit` (1..=10000), `offset`, `sort_order=asc`, `include_release_dates_with_no_data=true` (the docs say `false` excludes future dates). `realtime_start`/`realtime_end` keep their documented defaults. JSON shape per docs: `{"release_dates":[{"release_id":82,"date":"1997-02-10"}, …], "count", "offset", "limit", …}`.
- Docs caveat, kept verbatim in module docs: *"release dates are published by data sources and do not necessarily represent when data will be available on the FRED or ALFRED websites."*
- Each date → `DateOnly { tz: "America/New_York" }`. This zone is an **Architect convention** for US agencies, not a FRED statement (risk R-4). Key `Derived` = `"<release_id>:<date>"`.
- Configuration `release_ids: Vec<u32>` (≤ 64, default empty per PF-5). Instantiate one `CalendarSource` per configured release ID (none for an empty list). Use one snapshot and request per `release:<id>` scope, with `limit=10000, offset=0`. A count larger than returned rows yields `Partial(PageCap)` and `Degraded`. Otherwise use `Partial(SourceDeclaredPartial)` because FRED's vintage filters cannot attest a complete schedule window. The caller's schedule window filters only display results.
- Manifest: `id = "fred_release_dates"`, `region = "US"`, `asset_classes = ["MAC"]`, `protocols = ["rest"]`, `pit_vintages = false`, `byok_required = true`, `commercial_redistribution_allowed = false`, rate limit `fixed_window, 120 per 60 s` (the FRED figure already in `crates/sentinel-providers/AGENTS.md`). Terms: `https://fred.stlouisfed.org/docs/api/terms_of_use.html` (HTTP 200, not summarized here; PF-3).

#### 4.7.5 Human-curated official files (`curated/`, Copom & FOMC) — no network

- Monetary-policy calendars have no verified structured endpoint. `https://www.federalreserve.gov/monetarypolicy/fomccalendars.htm` is HTML (HTTP 200; it states *"Each meeting date is tentative until confirmed at the meeting immediately preceding it"* → `Tentative`). The BCB Copom page `https://www.bcb.gov.br/controleinflacao/calendarioreunioescopom` serves a JavaScript shell (HTTP 200, 2.8 KB, no data in HTML), and the undocumented `www.bcb.gov.br/api/servico/sitebcb/...` JSON (audit P-05: "JSON não documentado") is **excluded**. The Census Bureau's `economic-indicators/calendar-listview.html` is HTML-only and out of scope.
- `CuratedCalendarFile` loads a **user-local** TOML file (path given by the caller; never fetched, never committed with real dates in this Spec):
  ```toml
  schema = "sentinel.curated_calendar.v1"
  calendar_key = "copom"       # stable, locally configured feed identity
  authority = "BCB"            # or "FRB"
  region = "BR"                # or "US"
  tz = "America/Sao_Paulo"
  source_url = "https://www.bcb.gov.br/…"   # https + host allow-list: www.bcb.gov.br, www.federalreserve.gov
  source_document = "<official document title/number>"
  retrieved_on = "YYYY-MM-DD"  # provenance only; never used as known_at
  complete = true
  coverage_start = "YYYY-MM-DD"
  coverage_end = "YYYY-MM-DD"  # exclusive
  [[event]]
  id = "<stable id, unique in file>"
  kind = "policy_decision"     # policy_decision | policy_minutes | indicator_release | other
  title = "…"
  date = "YYYY-MM-DD"
  local_time = "HH:MM"         # optional; only when the official document states a time
  status = "scheduled"         # scheduled | tentative | cancelled
  ```
  `deny_unknown_fields`; ≤ 512 events; `provider_id = "curated_official"`; `scope = "<authority-lowercase>:<calendar_key>"`; `KeyStrength::SourceStable`. The caller confirms the authority and key against its configured scope. `complete = false` → `Partial(SourceDeclaredPartial)`. There is no `provider.toml` because the loader does no network I/O.

### 4.8 Fixtures & offline safety

- **SPEC-0028 policy and provenance:** add one policy row each for `bea_ics`, `bls_ics` and `fred_release_dates`. Set `export_class = "personal_use"`, `ai_exposure = "never"`, `fetch_mode = "opt_in_download"`, `default_enabled = false` and `implemented = true`. Use the merged schema's `tos_class`, source terms URL, LicenseRef and `verified_at` or explicit `unverified` fields. PF-3 determines these source-specific values before any live enablement. Set `fixtures = "econ_calendar/<id>"` and `canary_gap = "No live canary in SPEC-0031"`.
- Add one `[[fixture]]` row in `FIXTURES.toml` per new fixture, with exact relative path, matching provider, `origin = "synthetic"`, and the scripted status where relevant. Use `ibge` for a typed IBGE fixture. Place local curated and generic data inline in tests if no registered provider owns the fixture.
- Every file under `tests/fixtures/econ_calendar/` is **synthetic**. Fake titles ("Synthetic Indicator A"), ids ≥ `900000`, UIDs `*@example.invalid`, FRED `release_id` ≥ `9000`, and either a top-level `"_synthetic": true` (JSON), `X-SENTINEL-SYNTHETIC:TRUE` (ICS) or `# synthetic` (TOML). No byte is copied from a live response or from a paid source. A test asserts that every fixture file carries its marker.
- Required synthetic scenarios: DST spring-forward and fall-back days (New York 2027-03-14 / 2027-11-07; historic São Paulo DST for local wall time); a nonexistent local time; an ambiguous local time; typed IBGE rows with UTC timestamps and incomplete coverage; reschedule with `SEQUENCE` bump; stale `SEQUENCE`; `STATUS:CANCELLED`; disappearance inside vs outside coverage; a partial multi-page snapshot (page 3 fails); the mass-withdrawal guard; FRED derived-key move; a curated tentative event; a revision series with an identical re-capture; and surprise cases for each `SurpriseUnavailable` variant.
- Contract-test files named in the manifests' `contract_tests` (each must exist): `tests/econ_calendar_bea_contract.rs`, `tests/econ_calendar_bls_contract.rs`, `tests/econ_calendar_fred_contract.rs`. Cross-cutting tests: `tests/econ_calendar_ibge_mapping.rs`, `tests/econ_calendar_ics.rs`, `tests/econ_calendar_curated.rs`, `tests/econ_calendar_redaction.rs`, `tests/econ_calendar_fixtures.rs`. Core tests: `crates/sentinel-core/tests/econ_calendar_{schedule,snapshot,pit,revision,surprise,arrow}.rs`.
- All network I/O in tests uses SPEC-0004's `ScriptedTransport`. No test, benchmark or doctest opens a socket, and no live canary is added (audit P-08 canaries need their own clean-source decision).

### 4.9 Rule mapping

- **S1:** core module imports no workspace crate, HTTP, DB or tzdb; providers depends only on `sentinel-core` (unchanged `tools/check_deps.py` passes).
- **S2:** pure functions only, plus async `fetch_snapshot` with no lock held across `.await`; parsing is synchronous and bounded.
- **S3/D4:** the Arrow schema in §4.6.1; no JSON analytical payloads.
- **S4/D2:** no panel cache or topic is created here. The follow-up publishes through the DataHub only.
- **S5:** the FRED key is confined to the authenticated transport request and is redacted from URLs in diagnostics, logs, errors and `Debug`. A new `tests/econ_calendar_redaction.rs` covers this; the existing `tests/redaction.rs` is not edited.
- **S6:** no new dependency; no FinceptTerminal-derived code; every source manifest is `commercial_redistribution_allowed = false` until PF-3.
- **D1:** calendar events are not instruments. Series links use canonical `SeriesId`, and no raw vendor ticker is stored.
- **D3:** Apply the publication-time and unique-vintage rules in root AGENTS.md (PR #12), with SPEC-0010 A1 as a connector example. A schedule is a separate time axis. Preserve its stated precision and use the first-capture fallback for schedule facts whose publication time is unavailable. Versions stay immutable and every PIT read requires `as_of`.
- **D5:** `calendar_freshness` and `CalendarKnownAtBasis` / `PublicationEvidence` provenance.

---

## 5. Performance & RAM Budget

Measured by `benches/econ_calendar_bench.rs` (criterion, synthetic inputs generated in-process):
- `ics::parse` of a synthetic 2,000-event feed (≈ 0.5 MB): **< 10 ms** median.
- Mapping 5,000 typed `IbgeRelease` rows: **< 20 ms** median, excluding SPEC-0028's fetch and decode.
- `diff_snapshot` with 20,000 latest versions × 20,000 incoming events: **< 50 ms** median, `O(n log n)`.
- `select_calendar_as_of` over 100,000 versions: **< 30 ms** median.
- `to_record_batch` of 10,000 rows: **< 15 ms** median.
- Peak heap for one maximal snapshot (`MAX_EVENTS_PER_SNAPSHOT` events): **< 64 MB**. Pages are parsed and dropped one at a time, so `MAX_PAGES × MAX_RESPONSE_BYTES` is never resident at once.
- Anti-regression: no metric may regress by more than **+10 %** once recorded.

---

## 6. Deterministic Verification Commands

Run from the worktree root and paste literal output into `.sentinel/handoff.json`:

```bash
cargo check --workspace --all-targets
cargo clippy --workspace --all-targets -- -D warnings
cargo test -p sentinel-core --test 'econ_calendar_*'
cargo test -p sentinel-providers --test 'econ_calendar_*'
cargo test --workspace
cargo bench -p sentinel-providers --bench econ_calendar_bench -- --quick
cargo deny check
python3 tools/check_deps.py
python3 tools/sentinel_progress.py --local
git checkout -- docs/progress.json docs/history.jsonl docs/progress.html Cargo.lock 2>/dev/null || true
git diff --name-only main...HEAD
```

---

## 7. Binary Acceptance Criteria

- [ ] PF-1 is recorded as resolved before implementation. The implementation PR contains no live wiring. A later live integration has evidence for PF-2, PF-3 and PF-4 where applicable. `git diff --name-only main...HEAD -- crates/sentinel-providers/src/official/ibge crates/sentinel-core/src/calendar` is empty.
- [ ] `git diff --name-only main...HEAD` lists only §2 paths. `crates/sentinel-core/src/lib.rs` and `crates/sentinel-providers/src/official/mod.rs` each differ by exactly one added `pub mod econ_calendar;` line, and `crates/sentinel-providers/Cargo.toml` differs only by one `[[bench]]` stanza.
- [ ] `cargo tree -p sentinel-core` and `cargo tree -p sentinel-providers` show no new crate compared with `main`.
- [ ] `ScheduledFor::validate` tests: a `DateOnly` window of 23 h and of 25 h is accepted, 22 h and 26 h are rejected, and a `ZonedWallTime` whose `at` does not equal `local − offset` is rejected.
- [ ] DST tests (providers): New York 08:30 maps to `12:30Z` on an EDT date and to `13:30Z` on an EST date; 02:30 on the spring-forward day and 01:30 on the fall-back day are rejected as rows and make the snapshot `Partial(RejectedRows)`.
- [ ] A synthetic typed `IbgeRelease` with `released_at = 2027-03-23T12:00:00Z` retains that exact `UtcInstant`. A fixture carrying the early-hour fallback from §4.5.3 is omitted, counted, and never rendered as a scheduled midnight release. A changed schedule yields a new Derived key. Missing rows in a Partial IBGE snapshot produce no withdrawal, and an unknown reference end leaves `reference_period` absent.
- [ ] Run-length: diffing an identical snapshot twice yields zero drafts and `unchanged == n`.
- [ ] Reschedule: a `SourceStable` key with a moved `DTSTART` and `SEQUENCE` 0→1 yields one `Rescheduled { previous }` draft; an identical recapture creates zero drafts and keeps the marker; a lower `SEQUENCE` is ignored. FRED date changes yield `Added` and preserve the old row under Partial coverage.
- [ ] Cancellation: `STATUS:CANCELLED` yields source status `Cancelled { evidence: IcsStatusCancelled }` and change `Cancelled`; a plain disappearance never yields `Cancelled`.
- [ ] Partial: a 3-page fetch whose page 3 fails returns `Partial(PageFetchFailed { page: 3 })`, keeps the page 1–2 rows, and withdraws nothing even when prior events are missing.
- [ ] Coverage: in a Complete snapshot, a missing event whose window is inside coverage is `Withdrawn`, and one outside coverage is untouched. BCB and FRB files using the same event ID stay isolated, as do two distinct FRED release IDs, with no cross-scope withdrawals.
- [ ] Mass-withdrawal guard: removing 30 % of 40 active events from a Complete snapshot yields `effective_completeness == Partial(MassWithdrawalGuard)` and zero `Withdrawn` drafts, and its degraded result does not advance the last usable capture.
- [ ] PIT: with versions at `known_at` t1 (date D) and t2 (moved to D′), `select_calendar_as_of(as_of < t1)` is empty, `t1 ≤ as_of < t2` shows D, and `as_of ≥ t2` shows D′ with `previous = D`.
- [ ] `display_state`: a past-dated event without evidence is `DueUnconfirmed`; with an explicit valid link to a first non-preliminary vintage it is `Released`. An unrelated reference date, a future-known link, and a first print older than the schedule cannot establish release. An expired `realtime_end` does not hide the first print.
- [ ] `revision_marker`: three vintages with values `[1.0, 1.0, 1.2]` yield `Revised { revisions: 1 }`; a preliminary vintage followed by a final one yields `FirstPrint`; `as_of` before the first print yields `NotReleased`.
- [ ] Surprise: each `SurpriseUnavailable` variant has a test; `ConsensusPolicy::default()` makes every authorized-looking consensus `UnauthorizedConsensus`; a 13:02Z consensus for a 13:00Z release first captured at 13:05Z yields `PublicationTimeUnproven` without exact evidence and `ConsensusNotPreRelease` with it. Equality with exact `published_at` also yields `ConsensusNotPreRelease`. The happy path uses the first print (not the revision) and computes `standardized` only with `dispersion > 0`.
- [ ] `calendar_freshness`: `None` → `Stale`, 6 days → `DelayedEod`, 8 days → `Stale`. A usable `SourceDeclaredPartial` refreshes the badge and a degraded capture does not.
- [ ] `to_record_batch` matches `econ_calendar_arrow_schema()` field-for-field in the §4.6.1 order.
- [ ] Bounds: inputs over `MAX_RESPONSE_BYTES`, `MAX_EVENTS_PER_SNAPSHOT`, `MAX_ICS_UNFOLDED_LINE` and a title over 256 bytes each yield `Partial(<cap>)` or a row rejection, never a panic and never a `Complete` snapshot.
- [ ] Every new `provider.toml` parses with `ProviderManifest::from_toml_str` and has `commercial_redistribution_allowed = false`; `bls_ics::ENABLED_BY_DEFAULT == false`; `fred_release_dates` with an empty allow-list plans zero requests.
- [ ] Redaction: a scripted FRED call shows no API key in the recorded request `Debug`, in errors or in captured `tracing` output.
- [ ] Every file under `tests/fixtures/econ_calendar/` carries the synthetic marker (test-enforced). Tests assert zero transport calls for missing, mismatched or unverified policy, prohibited/manual mode, and absent, mismatched or future-dated grants. An authorized synthetic fixture over `ScriptedTransport` parses normally. SPEC-0028 policy and provenance tests pass with exactly one row per new provider and fixture.
- [ ] The curated loader rejects a non-allow-listed `source_url` host, unknown fields, duplicate ids and more than 512 events.
- [ ] Benchmarks in Section 5 meet their ceilings and their literal output is recorded.
- [ ] All commands in Section 6 exit with code `0` and literal outputs are recorded in the handoff artifact.
- [ ] `git diff --name-only` contains zero files outside Section 2 (`Scope & Ownership Boundary`).
- [ ] Zero unrelated auto-formatter churn outside lines changed for this Spec.

---

## Open Risks (Architect)

- **R-1 (medium):** SPEC-0028 M2 is a hard dependency. Its IBGE rows do not preserve the original date and precision for fallback timestamps or attest complete coverage (X-31-01).
- **R-3 (medium):** Release visibility follows observation capture. These schedule sources do not supply exact publication evidence for surprise.
- **R-4 (low):** FRED date-only rows use an `America/New_York` convention; a release published on a different local day would land in the wrong day window.
- **R-5 (low):** Without attested coverage, BEA/BLS disappearance leaves the last observed row visible until newer evidence arrives or the query window moves on.
- **R-6 (low):** Copom/FOMC depend on user-curated files, so their quality depends on human review; committing real curated data needs PF-3.

## References (verified 2026-12-07 unless noted)

- IBGE schedule and UTC parsing contract: SPEC-0028 section 4.5.3. That spec owns the official source reference.
- BEA: `https://www.bea.gov/news/schedule` and `https://www.bea.gov/news/schedule/ics/online-calendar-subscription.ics` (HTTP 200).
- BLS: `https://www.bls.gov/schedule/news_release/bls.ics` and `https://www.bls.gov/help/hlpical.htm` (both HTTP 403 to automated probe; content known only via search-result excerpts — **unverified**).
- FRED: `https://fred.stlouisfed.org/docs/api/fred/release_dates.html`, `https://fred.stlouisfed.org/docs/api/fred/releases_dates.html`, `https://fred.stlouisfed.org/docs/api/terms_of_use.html` (HTTP 200).
- Federal Reserve Board FOMC calendar: `https://www.federalreserve.gov/monetarypolicy/fomccalendars.htm` (HTTP 200, HTML).
- BCB Copom calendar page: `https://www.bcb.gov.br/controleinflacao/calendarioreunioescopom` (HTTP 200, JavaScript shell; no structured data verified).
- Census economic indicator calendar: `https://www.census.gov/economic-indicators/calendar-listview.html` (HTTP 200, HTML; out of scope).
- RFC 5545 (iCalendar) for the `ics.rs` subset.
