# SPEC-0031: Official Economic Release Calendars — Bitemporal Schedule Ingestion (BR/US) for ECAL, Revision Markers & Authorized-Consensus Surprise Rule

- **Spec ID:** `SPEC-0031`
- **Status:** `Draft`
- **Execution Wave:** `Wave 4 side lane (providers) — branched from main after SPEC-0028 M2 lands; path-disjoint from SPEC-0021 (ECAL panel), SPEC-0028 (BCB/IBGE parsers) and the BR rates Spec`
- **Model Routing (Implementer):** `Claude Opus 5.5 (high effort)` *(alternate: `Antigravity Gemini 4 Neon`)*
- **Model Routing (Reviewer):** `Antigravity Gemini 4 Neon (clean context, PR diff)` *(alternate: `Claude Opus 5.5 (high effort)`, clean context, never the implementing session)*.
- **Depends On:** `SPEC-0002` *(frozen `ProviderId`, `SeriesId`, `VintageId`, `MacroObservation`, `FreshnessBadge`, `CoreError`, jiff time types)*, `SPEC-0004` *(`HttpGateway`, `GatewayRequest`, `RateLimiter`, crate-local `SecretString`, `official::clock::Clock`, `ScriptedTransport`; its A3 first-capture rule)*, and `SPEC-0028` **M2** *(read-only §4.5.3 `IbgeRelease` and `IBGE_RELEASE_PRODUCTS`; read-only `sentinel_core::calendar`; PF-1)*. **Soft / contract-only:** `SPEC-0021` *(future ECAL consumer of the §4.6 Arrow contract; nothing in SPEC-0021 is implemented here)*.
- **Target Subsystem(s):** `crates/sentinel-core` *(new pure calendar module)*, `crates/sentinel-providers` *(new official calendar source adapters)*
- **Branch / Worktree Convention:** `feat/spec-0031-official-economic-calendars`
- **Architectural References:** `/AGENTS.md` (S1–S6, D1–D5), `crates/sentinel-core/AGENTS.md`, `crates/sentinel-providers/AGENTS.md`, `specs/SPEC-0004-providers-base-and-brapi.md` *(A3)*, `specs/SPEC-0006-datahub-and-arrow-ipc.md`, `specs/SPEC-0021-market-monitors-pack.md` *(`ECAL` is a linked neighbour, `cb.calendar` dataset)*, `docs/research/2026-12-07-personalbb-port-audit.md` *(P-40, P-05, P-16, §6, §7)*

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
- `crates/sentinel-providers/Cargo.toml` — **exactly one added `[[bench]]` stanza** (`name = "econ_calendar_bench"`, `harness = false`); zero dependency, feature or version edits

### Explicitly Reserved (owned by other Specs; DO NOT CREATE OR MODIFY)
- `crates/sentinel-providers/src/official/bcb/**` *(SPEC-0004 / SPEC-0028 parsers)*
- `crates/sentinel-providers/src/official/fred_alfred/**`, `crates/sentinel-providers/src/official/b3_cotahist/**` *(incl. `calendar.rs`: B3 sessions belong to the rates/calendar Specs)*
- `crates/sentinel-providers/src/{http,rate_limit,registry}/**`, `crates/sentinel-providers/src/{lib.rs,manifest.rs,error.rs}`, `crates/sentinel-providers/build.rs`, `crates/sentinel-providers/tests/{wiring.rs,common/**}`
- `crates/sentinel-core/src/{bitemporal.rs,provider.rs,datahub.rs,freshness.rs,registry.rs,commands.rs}`, `crates/sentinel-core/sentinel-cmd-macro/**` *(no new `DataHubTopic`, no `ProviderOutput` variant, no command-status promotion)*
- `apps/desktop/**`, `widgets/**`, `crates/sentinel-storage/**`, `crates/sentinel-host/**`, `crates/sentinel-squant/**`

### Shared Serialization Points (rebase and re-apply, never hand-merge)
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
- **Any code or text from FinceptTerminal** (AGPL-3.0; audit §6). Implementation is clean-room from the official documentation cited in §4.7 only.

---

## 4. Contracts & Types

### 4.0 Pre-Flight (blocking unless marked soft)

| ID | Check | Owner | Outcome if it fails |
|---|---|---|---|
| **PF-1** | SPEC-0028 M2 is merged with the typed IBGE contract and the read-only core calendar contract. | Architect | Defer implementation until both contracts land. Request changes to the upstream contract via X-31-01. |
| **PF-3** | Human license / terms review for each source (§4.7). No source is assumed redistributable: every new manifest ships `commercial_redistribution_allowed = false`. | Human | Manifests stay `false`; nothing is bundled. |
| **PF-4** *(soft)* | BLS access policy for automated clients: `bls.ics` and `hlpical.htm` returned HTTP 403 to an automated probe on 2026-12-07. | Human | `bls_ics` ships `enabled_by_default = false`; it is never enabled by User-Agent spoofing or by bypassing a block. |
| **PF-5** *(soft)* | Which FRED `release_id`s are relevant to ECAL. No release id is hard-coded by this Spec (SPEC-0021 §4.2 also says "verify the release id at implementation"). | Architect | The `fred_release_dates` allow-list ships empty and the adapter does nothing until it is configured. |

### 4.1 Core module layout & invariants (`sentinel_core::econ_calendar`)

- Pure, deterministic, `std` + existing core dependencies only (`jiff`, `serde`, `thiserror`, `arrow-array`, `arrow-schema`). **No new dependency, no `sha2`, no tz database:** core `jiff` is built without a bundled tzdb, so core **never converts** wall time to UTC. Every UTC instant is computed in `sentinel-providers` (`jiff` with `tzdb-bundle-always`) and core validates only the stored, already-converted values.
- Every error uses a `CoreError` variant that exists at base `55b48a0`: validation failures use `CoreError::identifier(kind, reason)` (`InvalidIdentifier`), and Arrow batch building uses `CoreError::Arrow`. No new `CoreError` variant is added (`error.rs` is not in §2).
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
    ZonedWallTime { local: jiff::civil::DateTime, tz: TzName, at: jiff::Timestamp, utc_offset_seconds: i32 },
    /// The source states only a day. `[window_start, window_end)` is that civil day in `tz`.
    DateOnly { date: jiff::civil::Date, tz: TzName, window_start: jiff::Timestamp, window_end: jiff::Timestamp },
}

#[non_exhaustive]
pub enum SchedulePrecision { Instant, Minute, Day }
```

Invariants (checked by `ScheduledFor::validate()`):
- `ZonedWallTime`: `at == local - utc_offset_seconds` exactly, and `|utc_offset_seconds| <= 18 h`.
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
    /// Same SourceStable key, changed `scheduled_for`; never emitted for Derived keys.
    Rescheduled { previous: ScheduledFor },
    /// Only with explicit evidence; absence is never cancellation.
    Cancelled { evidence: CancellationEvidence },
    /// Missing from a Complete snapshot whose coverage contains the event (§4.4).
    Withdrawn,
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

#[non_exhaustive] pub enum KnownAtBasis { FirstCapture }

pub struct ReleaseEventVersion {          // immutable once built
    pub key: ReleaseEventKey,
    pub content: ReleaseEventContent,
    pub known_at: jiff::Timestamp,        // instant Sentinel first held this version
    pub known_at_basis: KnownAtBasis,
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

#[non_exhaustive]
pub enum PartialReason {
    PageCap, PageFetchFailed { page: u32 }, RejectedRows { count: u32 },
    ByteCap, EventCap, StaleSequenceOnly, MassWithdrawalGuard, SourceDeclaredPartial,
}
#[non_exhaustive] pub enum Completeness { Complete, Partial(PartialReason) }

pub struct CalendarSnapshotMeta {
    pub snapshot_id: VintageId,
    pub source_provider: ProviderId,
    pub captured_at: jiff::Timestamp,
    pub coverage: CoverageWindow,
    pub completeness: Completeness,
    pub event_count: u32,
}
pub struct ObservedEvent { pub key: ReleaseEventKey, pub content: ReleaseEventContent }
pub struct CalendarSnapshot { pub meta: CalendarSnapshotMeta, pub events: Vec<ObservedEvent> }

#[non_exhaustive]
pub enum ChangeKind { Added, Changed, Rescheduled, Cancelled, Withdrawn }
pub struct VersionDraft { pub key: ReleaseEventKey, pub content: ReleaseEventContent, pub change: ChangeKind }
pub struct SnapshotDiff { pub drafts: Vec<VersionDraft>, pub unchanged: u32, pub ignored_stale_sequence: u32,
                          pub effective_completeness: Completeness }

/// Pure. `latest` = the latest version per key of the same source_provider.
pub fn diff_snapshot(latest: &[&ReleaseEventVersion], snap: &CalendarSnapshot) -> SnapshotDiff;
```

Rules (each one has a test in §7):
1. **Run-length, no duplicate vintages (P-16):** an incoming event whose `content` equals the latest version's content produces no draft (`unchanged += 1`). Re-capturing an identical calendar creates **zero** new versions.
2. **Stale sequence:** if both carry `source_sequence` and incoming `<` latest, the row is ignored (`ignored_stale_sequence += 1`).
3. **Reschedule:** same `SourceStable` key and changed `scheduled_for` → draft with `status = Rescheduled { previous: <latest scheduled_for> }`, unless the incoming status is `Cancelled`. A **Derived** key never yields `Rescheduled`: a moved FRED or IBGE date shows up as the old key `Withdrawn` (only under rule 5) plus a new key `Added`.
4. **Cancellation** only from explicit evidence (`STATUS:CANCELLED`, curated `status = "cancelled"`).
5. **Withdrawal** happens only when **all** of these hold: the effective completeness is `Complete`; the latest version is not already `Withdrawn` or `Cancelled`; its schedule window (`at`, or `[window_start, window_end)`) lies entirely inside `snap.meta.coverage`; and its key is absent from `snap.events`.
6. **Partial snapshots** can add and change versions but **never withdraw**. A snapshot is downgraded to `Partial` by the adapter on any page error, page/byte/event cap, or rejected row, because a rejected row must not be read as an absence.
7. **Mass-withdrawal guard:** if rule 5 would withdraw more than `max(5, 20 %)` of the latest non-terminal versions inside the coverage, `effective_completeness` becomes `Partial(MassWithdrawalGuard)` and nothing is withdrawn. This protects against a truncated feed or a layout change.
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

pub fn display_state(ev: &ReleaseEventVersion, obs: &[MacroObservation], as_of: jiff::Timestamp) -> DisplayState;

#[non_exhaustive]
pub enum RevisionMarker { NotReleased, FirstPrint, Revised { revisions: u16, latest_known_at: jiff::Timestamp } }
pub fn revision_marker(obs: &[MacroObservation], series: &SeriesId, observation_date: jiff::civil::Date,
                       as_of: jiff::Timestamp) -> RevisionMarker;
```

- `display_state` precedence: terminal statuses (`Cancelled`, `Withdrawn`) first, then `Released` (evidence exists **and** `observed_known_at <= as_of`), then `Tentative`/`Rescheduled`, then `Upcoming` (schedule start `> as_of`), otherwise `DueUnconfirmed`. A past date alone never yields `Released`.
- Downstream surfaces expose `publication_observed_by = observed_known_at` as an upper bound. A `FirstObservation` with `observed_known_at` **before** the event's schedule start is ignored as evidence, because it would show an earlier vintage, not this release.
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
}
#[non_exhaustive]
pub enum SurpriseUnavailable { NoConsensus, UnauthorizedConsensus, ConsensusNotPreRelease, ConsensusNotYetKnown,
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

pub fn compute_surprise(ev: &ReleaseEventVersion, actual_unit: &UnitTag, obs: &[MacroObservation],
                        consensus: Option<&ConsensusRecord>, policy: &ConsensusPolicy,
                        publication: Option<&ExactPublicationEvidence>, as_of: jiff::Timestamp) -> Result<Surprise, SurpriseUnavailable>;
```

Every condition below must hold, otherwise the function returns the matching `SurpriseUnavailable`. It **never returns `0.0` for "unknown"**:
1. `display_state(ev, obs, as_of)` is `Released`. A consensus is present, its authorization is permitted by `policy`, and `consensus.event == ev.key`.
2. `actual` is the **first non-preliminary print** visible `as_of` for `(consensus.series_id, consensus.observation_date)`, never a later revision. The series must be in `ev.content.series_links`, and `observation_date` must fall inside `reference_period` when one is set.
3. Exact publication evidence comes from an authoritative source and matches the event, series, observation date and actual vintage. Require `published_at <= actual.known_at` and `published_at <= publication.known_at <= as_of`. Absent, inconsistent or future-known evidence yields `PublicationTimeUnproven`. A schedule and a first-capture upper bound are insufficient.
4. `consensus.known_at <= as_of` and `consensus.known_at < publication.published_at` (strictly pre-release). Reject equality or later.
5. Units are equal. All values are finite. `standardized = difference / dispersion` only when `dispersion` is `Some(d)` with `d > 0` from the same record.

This Spec ships schedule adapters. Tests use synthetic consensus and exact publication evidence. A future ingestion spec can supply both contracts, with authoritative provenance for the release time and original capture timestamps.

### 4.6.1 ECAL row freshness & Arrow contract (`freshness.rs`, `arrow.rs`)

- `pub const CALENDAR_STALE_AFTER: Duration = 7 days;` `pub fn calendar_freshness(last_complete_capture: Option<Timestamp>, now: Timestamp) -> FreshnessBadge`: `None` → `Stale`; age `<= 7 d` → `DelayedEod` (`*`); otherwise `Stale`. A Partial snapshot never refreshes the badge (D5).
- `pub fn econ_calendar_arrow_schema() -> Schema` and `pub fn to_record_batch(rows: &[&ReleaseEventVersion]) -> Result<RecordBatch, CoreError>`. The field order is frozen for the ECAL follow-up:
  `event_id utf8`, `source_provider utf8`, `key_strength utf8`, `region utf8`, `authority utf8`, `kind utf8`, `title utf8`, `precision utf8`, `scheduled_utc timestamp[us, UTC]` (instant or `window_start`), `window_end_utc timestamp[us, UTC]?`, `local_wall utf8?`, `tz utf8?`, `utc_offset_seconds int32?`, `status utf8`, `previous_scheduled_utc timestamp[us, UTC]?`, `reference_start date32?`, `reference_end date32?`, `series_links list<utf8>`, `known_at timestamp[us, UTC]`, `vintage_id utf8`, `snapshot_id utf8`.
- Batches above 1,000 rows travel as Arrow only (S3/D4). This Spec defines the schema; it does **not** add the IPC command or topic.

### 4.7 Source adapters (`crates/sentinel-providers/src/official/econ_calendar/`)

#### 4.7.0 Common contract (`source.rs`, `stamp.rs`, `ics.rs`)

```rust
pub trait CalendarSource: Send + Sync {
    fn provider_id(&self) -> &sentinel_core::ProviderId;
    fn plan(&self, window: CoverageWindow) -> Result<Vec<GatewayRequest>, ProviderError>; // <= MAX_PAGES
    fn parse(&self, pages: &[RawResponse], captured_at: Timestamp, window: CoverageWindow)
        -> Result<CalendarSnapshot, ProviderError>;                                     // pure, offline
}
pub async fn fetch_snapshot(src: &dyn CalendarSource, gw: &HttpGateway, clock: &dyn Clock,
                            window: CoverageWindow) -> Result<CalendarSnapshot, ProviderError>;
pub fn stamp(diff: SnapshotDiff, meta: &CalendarSnapshotMeta) -> Result<Vec<ReleaseEventVersion>, ProviderError>;
```

- `CalendarSource` is intentionally **not** `sentinel_core::DataProvider`: this Spec adds no `ProviderOutput` variant, so the core contract and every existing `match` stay unchanged.
- Every HTTP call goes through `HttpGateway` and its `RateLimiter` (redirects off, redacted secrets; SPEC-0004 A3). A failed page after the first one returns a `Partial(PageFetchFailed)` snapshot with the rows parsed so far. A failed first page returns `Err`.
- `snapshot_id` = `ecal:<provider_id>:<captured_at RFC 3339 UTC, seconds>:<first 16 hex of SHA-256 over the canonical snapshot bytes>`. `vintage_id` = the same, with the hash taken over the canonical `(key, content)` encoding. Both are ≤ 128 bytes and built with the existing `sha2`.
- **Hard bounds** (`pub const`): `MAX_PAGES = 64`, `MAX_RESPONSE_BYTES = 4 MiB` per page, `MAX_EVENTS_PER_SNAPSHOT = 20_000`, `MAX_ICS_UNFOLDED_LINE = 8 KiB`, `MAX_TITLE_BYTES = 256`. Reaching a bound yields `Partial(<cap>)`, never silent truncation into a `Complete` snapshot.
- `ics.rs` is a **minimal RFC 5545 subset**, std-only, with no new crate. It supports: CRLF/LF line unfolding; `BEGIN/END:VEVENT`; `UID`; `SUMMARY` (unescaping `\\ \, \; \n`); `SEQUENCE`; `STATUS`; and `DTSTART` in four forms: `...Z` and `;VALUE=DATE-TIME:...Z` (→ `UtcInstant`), `;TZID=<IANA>:...` (→ `ZonedWallTime`, Reject disambiguation), and `;VALUE=DATE:YYYYMMDD` (→ `DateOnly` in the source-declared zone). It rejects at row level: `RRULE`/`RDATE` (recurrences), floating times, unknown `TZID`, and duplicate `UID` with equal `SEQUENCE`. Any rejected row → `Partial(RejectedRows)`. A source-specific marker property `X-SENTINEL-SYNTHETIC` is accepted and ignored (fixtures only).
- Strings are trimmed, control characters are rejected, and titles longer than 256 bytes are rejected (never truncated). Non-UTF-8 input is a `ProviderError` (malformed payload).

#### 4.7.1 IBGE releases from SPEC-0028 M2 (`ibge_calendar.rs`, BR)

- `from_ibge_releases(rows: &[IbgeRelease], captured_at: Timestamp, window: CoverageWindow) -> Result<CalendarSnapshot, ProviderError>` maps typed inputs from SPEC-0028 section 4.5.3. The upstream adapter owns the request, pagination, UTC decoding, rate limit and `ibge` manifest. The mapper performs zero I/O.
- Use `product` as title, `CalendarRegion::Br` and authority `IBGE`. Map `released_at` unchanged into `ScheduledFor::UtcInstant`. Its field name alone supplies no evidence of actual publication. Use `ReleaseKind::Other` while category metadata is unavailable. Use `IBGE_RELEASE_PRODUCTS` to identify documented products. Canonical `SeriesId` links require explicit mapping. `ref_start` participates in key derivation. Keep `reference_period = None` while its end is unknown.
- Derive the key as `ibge:<first 32 hex of SHA-256>` over the length-prefixed UTF-8 product, signed big-endian reference year, month byte (zero when absent) and canonical UTC release timestamp (including fractional seconds if present). Equal key and content within a snapshot collapse. Changing the schedule yields a new Derived key.
- The typed input does not attest coverage or absence. Mark every snapshot `Partial(SourceDeclaredPartial)`. Emit valid additions and preserve absent prior rows. Read the existing `sentinel_core::calendar` contract only for optional ANBIMA or exchange-session context when a caller names the applicable calendar. Economic release times never shift to a business day or session.
- **X-31-01 (requested amendment to SPEC-0028):** expose the source-stable event ID, category, reference-period end, explicit status and coverage completeness when verified. If an upstream source distinguishes scheduled time from verified actual publication, expose the distinction with provenance. Until an approved amendment lands, use the conservative mapping above and leave SPEC-0028-owned paths untouched.

#### 4.7.2 BEA release-schedule iCalendar (`bea_ics/`, US)

- **Endpoint (verified 2026-12-07, HTTP 200, `text/plain`, 169 `VEVENT`s):** `GET https://www.bea.gov/news/schedule/ics/online-calendar-subscription.ics`, linked from `https://www.bea.gov/news/schedule`. Observed properties: `UID`, `SUMMARY`, `DTSTART` in both `...Z` and `;VALUE=DATE-TIME:...Z` forms, `DURATION`, `DTSTAMP`, `SEQUENCE` (values 0–2 seen), and calendar-level `X-WR-TIMEZONE:America/New_York`. No `STATUS` line was observed, so cancellations are expected to show up as removal (→ rule 5 and the guard).
- `DTSTAMP` is kept out of `known_at` (§4.3). Coverage of a Complete snapshot = `[min DTSTART day start, max DTSTART day end)` in `America/New_York`.
- Manifest: `id = "bea_ics"`, `region = "US"`, `asset_classes = ["MAC"]`, `protocols = ["rest"]`, `pit_vintages = false`, `byok_required = false`, `commercial_redistribution_allowed = false`, `rate_limit = sequential_burst_one, 1 per 60 s`. No published rate limit was found; the conservative pacing is an Architect choice, not a vendor statement.

#### 4.7.3 BLS release-calendar iCalendar (`bls_ics/`, US) — disabled by default (PF-4)

- **Documented URL:** `https://www.bls.gov/schedule/news_release/bls.ics`. The BLS help page `https://www.bls.gov/help/hlpical.htm` describes the subscription and a tentative weekly update; it is cited through search results because the page itself answered **HTTP 403** to an automated probe. **Reachability from an automated client is unverified.**
- Same `ics.rs` parser. The source zone for `VALUE=DATE` and `TZID`-less forms is `America/New_York` only if the feed declares it; otherwise those rows are rejected.
- `pub const ENABLED_BY_DEFAULT: bool = false;` Only a synthetic fixture is tested. Manifest as §4.7.2 with `id = "bls_ics"`.

#### 4.7.4 FRED per-release dates (`fred_release_dates/`, US)

- **Endpoint (documented, verified 2026-12-07):** `GET https://api.stlouisfed.org/fred/release/dates` — docs `https://fred.stlouisfed.org/docs/api/fred/release_dates.html`. Parameters used: `api_key` (BYOK, crate-local `SecretString`, redacted), `release_id` (required), `file_type=json`, `limit` (1..=10000), `offset`, `sort_order=asc`, `include_release_dates_with_no_data=true` (the docs say `false` excludes future dates). `realtime_start`/`realtime_end` keep their documented defaults. JSON shape per docs: `{"release_dates":[{"release_id":82,"date":"1997-02-10"}, …], "count", "offset", "limit", …}`.
- Docs caveat, kept verbatim in module docs: *"release dates are published by data sources and do not necessarily represent when data will be available on the FRED or ALFRED websites."*
- Each date → `DateOnly { tz: "America/New_York" }`. This zone is an **Architect convention** for US agencies, not a FRED statement (risk R-4). Key `Derived` = `"<release_id>:<date>"`.
- Configuration `release_ids: Vec<u32>` (≤ 64, default **empty** per PF-5). Each release is its own coverage scope: a snapshot is Complete per release only when `offset + count` paging finished. Rule 5 compares only keys of the same `release_id`.
- Manifest: `id = "fred_release_dates"`, `region = "US"`, `asset_classes = ["MAC"]`, `protocols = ["rest"]`, `pit_vintages = false`, `byok_required = true`, `commercial_redistribution_allowed = false`, rate limit `fixed_window, 120 per 60 s` (the FRED figure already in `crates/sentinel-providers/AGENTS.md`). Terms: `https://fred.stlouisfed.org/docs/api/terms_of_use.html` (HTTP 200, not summarized here; PF-3).

#### 4.7.5 Human-curated official files (`curated/`, Copom & FOMC) — no network

- Monetary-policy calendars have no verified structured endpoint. `https://www.federalreserve.gov/monetarypolicy/fomccalendars.htm` is HTML (HTTP 200; it states *"Each meeting date is tentative until confirmed at the meeting immediately preceding it"* → `Tentative`). The BCB Copom page `https://www.bcb.gov.br/controleinflacao/calendarioreunioescopom` serves a JavaScript shell (HTTP 200, 2.8 KB, no data in HTML), and the undocumented `www.bcb.gov.br/api/servico/sitebcb/...` JSON (audit P-05: "JSON não documentado") is **excluded**. The Census Bureau's `economic-indicators/calendar-listview.html` is HTML-only and out of scope.
- `CuratedCalendarFile` loads a **user-local** TOML file (path given by the caller; never fetched, never committed with real dates in this Spec):
  ```toml
  schema = "sentinel.curated_calendar.v1"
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
  `deny_unknown_fields`; ≤ 512 events; `provider_id = "curated_official"`; `KeyStrength::SourceStable`. `complete = false` → `Partial(SourceDeclaredPartial)`. There is no `provider.toml` because the loader does no network I/O.

### 4.8 Fixtures & offline safety

- Every file under `tests/fixtures/econ_calendar/` is **synthetic**. Fake titles ("Synthetic Indicator A"), ids ≥ `900000`, UIDs `*@example.invalid`, FRED `release_id` ≥ `9000`, and either a top-level `"_synthetic": true` (JSON), `X-SENTINEL-SYNTHETIC:TRUE` (ICS) or `# synthetic` (TOML). No byte is copied from a live response or from a paid source. A test asserts that every fixture file carries its marker.
- Required synthetic scenarios: DST spring-forward and fall-back days (New York 2027-03-14 / 2027-11-07; historic São Paulo DST for local wall time); a nonexistent local time; an ambiguous local time; typed IBGE rows with UTC timestamps and incomplete coverage; reschedule with `SEQUENCE` bump; stale `SEQUENCE`; `STATUS:CANCELLED`; disappearance inside vs outside coverage; a partial multi-page snapshot (page 3 fails); the mass-withdrawal guard; FRED derived-key move; a curated tentative event; a revision series with an identical re-capture; and surprise cases for each `SurpriseUnavailable` variant.
- Contract-test files named in the manifests' `contract_tests` (each must exist): `tests/econ_calendar_bea_contract.rs`, `tests/econ_calendar_bls_contract.rs`, `tests/econ_calendar_fred_contract.rs`. Cross-cutting tests: `tests/econ_calendar_ibge_mapping.rs`, `tests/econ_calendar_ics.rs`, `tests/econ_calendar_curated.rs`, `tests/econ_calendar_redaction.rs`, `tests/econ_calendar_fixtures.rs`. Core tests: `crates/sentinel-core/tests/econ_calendar_{schedule,snapshot,pit,revision,surprise,arrow}.rs`.
- All network I/O in tests uses SPEC-0004's `ScriptedTransport`. No test, benchmark or doctest opens a socket, and no live canary is added (audit P-08 canaries need their own clean-source decision).

### 4.9 Rule mapping

- **S1:** core module imports no workspace crate, HTTP, DB or tzdb; providers depends only on `sentinel-core` (unchanged `tools/check_deps.py` passes).
- **S2:** pure functions only, plus async `fetch_snapshot` with no lock held across `.await`; parsing is synchronous and bounded.
- **S3/D4:** the Arrow schema in §4.6.1; no JSON analytical payloads.
- **S4/D2:** no panel cache or topic is created here. The follow-up publishes through the DataHub only.
- **S5:** the FRED key never appears in URLs, logs, errors or `Debug`. A new `tests/econ_calendar_redaction.rs` covers this; the existing `tests/redaction.rs` is not edited.
- **S6:** no new dependency; no FinceptTerminal-derived code; every source manifest is `commercial_redistribution_allowed = false` until PF-3.
- **D1:** calendar events are not instruments. Series links use canonical `SeriesId`, and no raw vendor ticker is stored.
- **D3:** `(scheduled_for, known_at, vintage_id)` are kept distinct; versions are immutable; reads require `as_of`.
- **D5:** `calendar_freshness` and `KnownAtBasis` / `PublicationEvidence` provenance.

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
cargo test -p sentinel-core econ_calendar
cargo test -p sentinel-providers econ_calendar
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

- [ ] PF-1 and PF-3 are recorded as resolved in the implementation PR before work starts. `git diff --name-only main...HEAD -- crates/sentinel-providers/src/official/ibge crates/sentinel-core/src/calendar` is empty.
- [ ] `git diff --name-only main...HEAD` lists only §2 paths. `crates/sentinel-core/src/lib.rs` and `crates/sentinel-providers/src/official/mod.rs` each differ by exactly one added `pub mod econ_calendar;` line, and `crates/sentinel-providers/Cargo.toml` differs only by one `[[bench]]` stanza.
- [ ] `cargo tree -p sentinel-core` and `cargo tree -p sentinel-providers` show no new crate compared with `main`.
- [ ] `ScheduledFor::validate` tests: a `DateOnly` window of 23 h and of 25 h is accepted, 22 h and 26 h are rejected, and a `ZonedWallTime` whose `at` does not equal `local − offset` is rejected.
- [ ] DST tests (providers): New York 08:30 maps to `12:30Z` on an EDT date and to `13:30Z` on an EST date; 02:30 on the spring-forward day and 01:30 on the fall-back day are rejected as rows and make the snapshot `Partial(RejectedRows)`.
- [ ] A synthetic typed `IbgeRelease` with `released_at = 2027-03-23T12:00:00Z` retains that exact `UtcInstant`. A changed schedule yields a new Derived key. Missing rows in a Partial IBGE snapshot produce no withdrawal, and an unknown reference end leaves `reference_period` absent.
- [ ] Run-length: diffing an identical snapshot twice yields zero drafts and `unchanged == n`.
- [ ] Reschedule: a `SourceStable` key with a moved `DTSTART` and `SEQUENCE` 0→1 yields one `Rescheduled { previous }` draft; a lower `SEQUENCE` is ignored; a FRED derived key move yields `Added` plus (Complete snapshot) `Withdrawn`, and never `Rescheduled`.
- [ ] Cancellation: `STATUS:CANCELLED` yields `Cancelled { IcsStatusCancelled }`; a plain disappearance never yields `Cancelled`.
- [ ] Partial: a 3-page fetch whose page 3 fails returns `Partial(PageFetchFailed { page: 3 })`, keeps the page 1–2 rows, and withdraws nothing even when prior events are missing.
- [ ] Coverage: in a Complete snapshot, a missing event whose window is inside coverage is `Withdrawn`, and one outside coverage is untouched.
- [ ] Mass-withdrawal guard: removing 30 % of 40 active events from a Complete snapshot yields `effective_completeness == Partial(MassWithdrawalGuard)` and zero `Withdrawn` drafts.
- [ ] PIT: with versions at `known_at` t1 (date D) and t2 (moved to D′), `select_calendar_as_of(as_of < t1)` is empty, `t1 ≤ as_of < t2` shows D, and `as_of ≥ t2` shows D′ with `previous = D`.
- [ ] `display_state`: a past-dated event without evidence is `DueUnconfirmed`; with a linked first non-preliminary vintage visible `as_of` it is `Released`; that same vintage is not evidence when `as_of` precedes its `known_at`.
- [ ] `revision_marker`: three vintages with values `[1.0, 1.0, 1.2]` yield `Revised { revisions: 1 }`; a preliminary vintage followed by a final one yields `FirstPrint`; `as_of` before the first print yields `NotReleased`.
- [ ] Surprise: each `SurpriseUnavailable` variant has a test; `ConsensusPolicy::default()` makes every authorized-looking consensus `UnauthorizedConsensus`; a 13:02Z consensus for a 13:00Z release first captured at 13:05Z yields `PublicationTimeUnproven` without exact evidence and `ConsensusNotPreRelease` with it. Equality with exact `published_at` also yields `ConsensusNotPreRelease`. The happy path uses the first print (not the revision) and computes `standardized` only with `dispersion > 0`.
- [ ] `calendar_freshness`: `None` → `Stale`, 6 days → `DelayedEod`, 8 days → `Stale`.
- [ ] `to_record_batch` matches `econ_calendar_arrow_schema()` field-for-field in the §4.6.1 order.
- [ ] Bounds: inputs over `MAX_RESPONSE_BYTES`, `MAX_EVENTS_PER_SNAPSHOT`, `MAX_ICS_UNFOLDED_LINE` and a title over 256 bytes each yield `Partial(<cap>)` or a row rejection, never a panic and never a `Complete` snapshot.
- [ ] Every new `provider.toml` parses with `ProviderManifest::from_toml_str` and has `commercial_redistribution_allowed = false`; `bls_ics::ENABLED_BY_DEFAULT == false`; `fred_release_dates` with an empty allow-list plans zero requests.
- [ ] Redaction: a scripted FRED call shows no API key in the recorded request `Debug`, in errors or in captured `tracing` output.
- [ ] Every file under `tests/fixtures/econ_calendar/` carries the synthetic marker (test-enforced). `cargo test` performs zero live network calls (only `ScriptedTransport`).
- [ ] The curated loader rejects a non-allow-listed `source_url` host, unknown fields, duplicate ids and more than 512 events.
- [ ] Benchmarks in Section 5 meet their ceilings and their literal output is recorded.
- [ ] All commands in Section 6 exit with code `0` and literal outputs are recorded in the handoff artifact.
- [ ] `git diff --name-only` contains zero files outside Section 2 (`Scope & Ownership Boundary`).
- [ ] Zero unrelated auto-formatter churn outside lines changed for this Spec.

---

## Open Risks (Architect)

- **R-1 (medium):** SPEC-0028 M2 is a hard dependency. The typed IBGE output does not attest source identity or complete coverage (X-31-01).
- **R-3 (medium):** Release visibility follows observation capture. These schedule sources do not supply exact publication evidence for surprise.
- **R-4 (low):** FRED date-only rows use an `America/New_York` convention; a release published on a different local day would land in the wrong day window.
- **R-5 (low):** The BEA/BLS feeds show cancellations as removal. Rule 5 plus the guard mitigates this, but an edge-of-coverage removal can't be classified.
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
