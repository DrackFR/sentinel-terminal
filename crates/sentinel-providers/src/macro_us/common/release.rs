//! Release evidence port and supplier selection rules R1–R6 (SPEC-0034 §4.3).
//!
//! This module defines the resolver-neutral [`ReleaseSource`] port, the closed list of
//! 14 release program ids (§4.3.2), and [`select_release_events`], which enforces the
//! conservative D3 supplier contract (R1–R6).

use std::collections::HashMap;

use jiff::civil::{Date, DateTime, Time};
use jiff::{SignedDuration, Timestamp};

use super::attribution::RevisionClass;
use super::meta::UsDiagnostics;
use crate::error::ProviderError;
use crate::global::time::{resolve_tz, wall_clock_in_tz, TZ_NEW_YORK};
use crate::official::common::date_known_at;

/// Stable program key, e.g. `"bls.cpi"`. The list is closed (§4.3.2).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct ReleaseProgramId(pub &'static str);

/// BLS Consumer Price Index (CPI-U, CPI-W, C-CPI-U).
pub const BLS_CPI: ReleaseProgramId = ReleaseProgramId("bls.cpi");
/// BLS Employment Situation (CES, CPS).
pub const BLS_EMPSIT: ReleaseProgramId = ReleaseProgramId("bls.empsit");
/// BLS Job Openings and Labor Turnover Survey.
pub const BLS_JOLTS: ReleaseProgramId = ReleaseProgramId("bls.jolts");
/// BLS Producer Price Index.
pub const BLS_PPI: ReleaseProgramId = ReleaseProgramId("bls.ppi");
/// BLS Employment Cost Index.
pub const BLS_ECI: ReleaseProgramId = ReleaseProgramId("bls.eci");
/// BLS Productivity and Costs.
pub const BLS_PRODUCTIVITY: ReleaseProgramId = ReleaseProgramId("bls.productivity");
/// BLS U.S. Import and Export Price Indexes.
pub const BLS_MXP: ReleaseProgramId = ReleaseProgramId("bls.mxp");
/// Every event of the BLS calendar.
pub const BLS_ANY: ReleaseProgramId = ReleaseProgramId("bls.any");
/// Every event of the BEA calendar.
pub const BEA_ANY: ReleaseProgramId = ReleaseProgramId("bea.any");
/// EIA Weekly Petroleum Status Report (`max_gap = 3 h`).
pub const EIA_WPSR: ReleaseProgramId = ReleaseProgramId("eia.wpsr");
/// EIA Gasoline and Diesel Fuel Update (`max_gap = 3 h`).
pub const EIA_GASDIESEL: ReleaseProgramId = ReleaseProgramId("eia.gasdiesel");
/// Treasury Daily Treasury Statement (`reference` = `record_date`).
pub const FISCAL_DTS: ReleaseProgramId = ReleaseProgramId("fiscal.dts");
/// Treasury Monthly Treasury Statement (`reference` = report `record_date`).
pub const FISCAL_MTS: ReleaseProgramId = ReleaseProgramId("fiscal.mts");
/// CFTC Commitments of Traders (`reference` = as-of Tuesday).
pub const CFTC_COT: ReleaseProgramId = ReleaseProgramId("cftc.cot");

/// Closed list of all 14 program ids (§4.3.2). Note: `eia.wngsr` is deliberately absent
/// because out-of-cycle WNGSR revisions break assumption A.
pub const ALL_PROGRAMS: [ReleaseProgramId; 14] = [
    BLS_CPI,
    BLS_EMPSIT,
    BLS_JOLTS,
    BLS_PPI,
    BLS_ECI,
    BLS_PRODUCTIVITY,
    BLS_MXP,
    BLS_ANY,
    BEA_ANY,
    EIA_WPSR,
    EIA_GASDIESEL,
    FISCAL_DTS,
    FISCAL_MTS,
    CFTC_COT,
];

/// Maximum Rule L gap for `program` (§4.3.2): 3 h for EIA programs, 72 h for all others.
#[must_use]
pub const fn program_max_gap(program: ReleaseProgramId) -> SignedDuration {
    match program.0.as_bytes() {
        b"eia.wpsr" | b"eia.gasdiesel" => SignedDuration::from_hours(3),
        _ => SignedDuration::from_hours(72),
    }
}

/// Smallest `max_gap` across `programs`, or `0` when `programs` is empty.
#[must_use]
pub fn min_max_gap(programs: &[ReleaseProgramId]) -> SignedDuration {
    programs
        .iter()
        .copied()
        .map(program_max_gap)
        .min()
        .unwrap_or(SignedDuration::ZERO)
}

/// Whether `program` is an agency-wide `.any` catch-all (evidence only, never `is_late`).
#[must_use]
pub fn is_any_program(program: ReleaseProgramId) -> bool {
    program.0.ends_with(".any")
}

/// A release instant the fold may use. Built only by [`select_release_events`] (R1–R6)
/// or, in tests, by hand through [`StaticReleases`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReleaseEvent {
    /// Program id.
    pub program: ReleaseProgramId,
    /// Confirmed schedule instant of the event's latest non-terminal version (R1–R4).
    pub released_at: Timestamp,
    /// Publication key the release covers, when the program defines one (§4.3.2).
    pub reference: Option<Date>,
    /// Free label from the calendar (e.g. `"Second Estimate"`); provenance only.
    pub label: Option<String>,
}

/// What a supplier returns for one program and one window, as its calendar stood at
/// `as_of` (R1–R6).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ReleaseSelection {
    /// Confirmed events (R4), `from <= released_at <= to`, sorted ascending (R6).
    pub events: Vec<ReleaseEvent>,
    /// R3 instants of events whose latest non-terminal version (R1, R2) is NOT confirmed
    /// under R4, with `from <= instant <= to`, sorted ascending, deduplicated.
    pub pending: Vec<Timestamp>,
    /// Candidates of `program` that survived R1 and R2 but whose instant R3 could not
    /// compute. They are in neither list.
    pub row_errors: u32,
}

/// Release-calendar port. Synchronous: suppliers pre-load their calendars.
/// The fold always passes `as_of = C`.
pub trait ReleaseSource: Send + Sync + std::fmt::Debug {
    /// Returns confirmed events, pending instants, and row errors for `program` in
    /// `[from, to]` as the calendar stood at `as_of`.
    fn releases(
        &self,
        program: ReleaseProgramId,
        from: Timestamp,
        to: Timestamp,
        as_of: Timestamp,
    ) -> ReleaseSelection;
}

/// Default when no calendar is wired: an empty selection, so every `known_at` falls back
/// to capture evidence (rule C).
#[derive(Debug, Default, Clone, Copy)]
pub struct NoReleases;

impl ReleaseSource for NoReleases {
    fn releases(
        &self,
        _program: ReleaseProgramId,
        _from: Timestamp,
        _to: Timestamp,
        _as_of: Timestamp,
    ) -> ReleaseSelection {
        ReleaseSelection::default()
    }
}

/// Pre-resolved events, for fold tests only. Returns the events of `program` inside
/// `[from, to]` with `released_at <= as_of`, empty `pending` and `row_errors = 0`.
#[derive(Debug, Default, Clone)]
pub struct StaticReleases(pub Vec<ReleaseEvent>);

impl ReleaseSource for StaticReleases {
    fn releases(
        &self,
        program: ReleaseProgramId,
        from: Timestamp,
        to: Timestamp,
        as_of: Timestamp,
    ) -> ReleaseSelection {
        let mut events: Vec<ReleaseEvent> = self
            .0
            .iter()
            .filter(|e| {
                e.program == program
                    && e.released_at >= from
                    && e.released_at <= to
                    && e.released_at <= as_of
            })
            .cloned()
            .collect();
        events.sort_by_key(|e| e.released_at);
        ReleaseSelection {
            events,
            pending: Vec::new(),
            row_errors: 0,
        }
    }
}

/// Schedule as the calendar states it (resolver-neutral, §4.3.1).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ScheduleInstant {
    /// Already a UTC instant.
    Utc(Timestamp),
    /// Local wall-clock date/time in an IANA timezone (DST-aware, `.later()` on ambiguity).
    Zoned {
        /// Local date and time.
        local: DateTime,
        /// IANA timezone name.
        tz: String,
    },
    /// Date-only field mapped via `date_known_at(date, tz)` (start of next day in `tz`).
    DateOnly {
        /// Civil date.
        date: Date,
        /// IANA timezone name.
        tz: String,
    },
    /// The supplier could not map the source's schedule or status. R3 counts a row error.
    Unmappable,
}

/// One version of one calendar event, as a supplier holds it (§4.3.1).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CalendarCandidate {
    /// Target release program.
    pub program: ReleaseProgramId,
    /// Supplier's stable event key.
    pub event_key: String,
    /// When the supplier first held this version.
    pub version_known_at: Timestamp,
    /// Scheduled instant representation.
    pub schedule: ScheduleInstant,
    /// `true` for cancelled or withdrawn versions (R2).
    pub terminal: bool,
    /// `captured_at` of usable calendar snapshots that held this exact version (R4).
    pub confirmed_at: Vec<Timestamp>,
    /// Publication key covered by this release, when defined by the program.
    pub reference: Option<Date>,
    /// Free label from the calendar (provenance only).
    pub label: Option<String>,
}

/// Local wall-clock -> UTC in an IANA zone with jiff's bundled tzdb, DST-aware,
/// `.later()` on an ambiguous or skipped wall time (Rule D3).
///
/// Delegates to SPEC-0010's [`crate::global::time::resolve_tz`] and
/// [`crate::global::time::wall_clock_in_tz`].
pub fn local_release(date: Date, time: Time, tz: &str) -> Result<Timestamp, ProviderError> {
    let zone = resolve_tz(tz)?;
    wall_clock_in_tz(date.to_datetime(time), &zone)
}

fn resolve_schedule(schedule: &ScheduleInstant) -> Result<Timestamp, ProviderError> {
    match schedule {
        ScheduleInstant::Utc(t) => Ok(*t),
        ScheduleInstant::Zoned { local, tz } => local_release(local.date(), local.time(), tz),
        ScheduleInstant::DateOnly { date, tz } => {
            let zone = resolve_tz(tz)?;
            date_known_at(*date, &zone)
        }
        ScheduleInstant::Unmappable => {
            Err(ProviderError::Unsupported("unmappable schedule".into()))
        }
    }
}

/// Applies supplier rules R1–R6 to `candidates` for `program` in `[from, to]` as of `as_of`.
///
/// Pure and total: row errors are counted in [`ReleaseSelection::row_errors`] and never guessed.
#[must_use]
pub fn select_release_events(
    candidates: &[CalendarCandidate],
    program: ReleaseProgramId,
    from: Timestamp,
    to: Timestamp,
    as_of: Timestamp,
) -> ReleaseSelection {
    // R1: Calendar view at `as_of` — latest version per event_key (ties -> later slice index).
    let mut latest: HashMap<&str, (usize, &CalendarCandidate)> =
        HashMap::with_capacity(candidates.len().min(4096));
    for (idx, cand) in candidates.iter().enumerate() {
        if cand.program != program || cand.version_known_at > as_of {
            continue;
        }
        latest
            .entry(cand.event_key.as_str())
            .and_modify(|cur| {
                if cand.version_known_at >= cur.1.version_known_at {
                    *cur = (idx, cand);
                }
            })
            .or_insert((idx, cand));
    }

    let mut keyed_events: Vec<(&str, ReleaseEvent)> = Vec::new();
    let mut pending: Vec<Timestamp> = Vec::new();
    let mut row_errors: u32 = 0;

    for (event_key, (_, cand)) in latest {
        // R2: Drop terminal versions.
        if cand.terminal {
            continue;
        }
        // R3: Compute the single UTC instant; failure is a non-windowed row error.
        let Ok(instant) = resolve_schedule(&cand.schedule) else {
            row_errors = row_errors.saturating_add(1);
            continue;
        };
        // R4: Confirmed iff some capture in `confirmed_at` satisfies `instant <= c <= as_of`.
        let confirmed = cand
            .confirmed_at
            .iter()
            .any(|&c| instant <= c && c <= as_of);
        if from > to {
            continue;
        }
        if confirmed {
            // R6: Apply inclusive window `[from, to]` on the confirmed upper-bound instant.
            if instant < from || instant > to {
                continue;
            }
            keyed_events.push((
                event_key,
                ReleaseEvent {
                    program: cand.program,
                    released_at: instant,
                    reference: cand.reference,
                    label: cand.label.clone(),
                },
            ));
        } else if let ScheduleInstant::DateOnly { date, tz } = &cand.schedule {
            // D3 guard for Rule L: an unconfirmed DateOnly release may already have been
            // published on `date` even though its R3 upper bound is `date + 1 00:00` in `tz`.
            // If `date` has started by `to` and its upper bound is at or after `from`, emit
            // a pending instant clamped into `[from, to]` so Rule L never dates a same-day
            // value back to an earlier confirmed release.
            let Ok(day_start) = local_release(*date, Time::MIN, tz) else {
                row_errors = row_errors.saturating_add(1);
                continue;
            };
            if day_start <= to && instant >= from {
                pending.push(instant.min(to));
            }
        } else if instant >= from && instant <= to {
            pending.push(instant);
        }
    }

    // R6: Sort events by (released_at, event_key); sort & dedup pending.
    keyed_events
        .sort_by(|(ka, ea), (kb, eb)| ea.released_at.cmp(&eb.released_at).then_with(|| ka.cmp(kb)));
    let events = keyed_events.into_iter().map(|(_, e)| e).collect();
    pending.sort_unstable();
    pending.dedup();

    ReleaseSelection {
        events,
        pending,
        row_errors,
    }
}

/// Supplier over [`CalendarCandidate`]s. [`ReleaseSource::releases`] is exact delegation to
/// [`select_release_events`].
#[derive(Debug, Default, Clone)]
pub struct CandidateReleases(pub Vec<CalendarCandidate>);

impl ReleaseSource for CandidateReleases {
    fn releases(
        &self,
        program: ReleaseProgramId,
        from: Timestamp,
        to: Timestamp,
        as_of: Timestamp,
    ) -> ReleaseSelection {
        select_release_events(&self.0, program, from, to, as_of)
    }
}

/// Collected release evidence for a capture at `captured_at` (§4.3.3).
#[derive(Debug, Clone)]
pub struct CollectedReleases {
    /// Confirmed events merged across all programs of the series.
    pub events: Vec<ReleaseEvent>,
    /// Unconfirmed pending instants merged and deduplicated across all programs.
    pub pending: Vec<Timestamp>,
    /// Minimum `max_gap` across the series' programs.
    pub max_gap: SignedDuration,
}

/// Queries `releases` once per program of the series and merges the selections per §4.3.3.
///
/// If the summed `row_errors` is non-zero, records it in `diagnostics.release_row_errors`,
/// emits a `tracing::warn!` (provider and program ids only), and returns empty `events` and
/// `pending` so every row of the capture falls back to rule C.
pub fn collect_releases(
    releases: &dyn ReleaseSource,
    provider_id: &'static str,
    class: RevisionClass,
    programs: &[ReleaseProgramId],
    captured_at: Timestamp,
    earliest_pub_key: Option<Date>,
    diagnostics: &mut UsDiagnostics,
) -> CollectedReleases {
    let max_gap = min_max_gap(programs);
    if programs.is_empty() {
        return CollectedReleases {
            events: Vec::new(),
            pending: Vec::new(),
            max_gap,
        };
    }

    let gap_start = captured_at.checked_sub(max_gap).unwrap_or(Timestamp::MIN);
    let t0 = match (class, earliest_pub_key) {
        (RevisionClass::FrozenPerPublication, Some(day)) => {
            match local_release(day, Time::MIN, TZ_NEW_YORK) {
                Ok(day_start) => gap_start.min(day_start),
                Err(_) => gap_start,
            }
        }
        _ => gap_start,
    };

    let mut events = Vec::new();
    let mut pending = Vec::new();
    let mut total_errors: u32 = 0;

    for &program in programs {
        let sel = releases.releases(program, t0, captured_at, captured_at);
        total_errors = total_errors.saturating_add(sel.row_errors);
        events.extend(sel.events);
        pending.extend(sel.pending);
    }

    if total_errors > 0 {
        diagnostics.release_row_errors =
            diagnostics.release_row_errors.saturating_add(total_errors);
        let prog_names: Vec<&'static str> = programs.iter().map(|p| p.0).collect();
        tracing::warn!(
            provider = provider_id,
            programs = ?prog_names,
            row_errors = total_errors,
            "release selection reported row errors; disabling calendar evidence for capture"
        );
        return CollectedReleases {
            events: Vec::new(),
            pending: Vec::new(),
            max_gap,
        };
    }

    events.sort_by_key(|e| e.released_at);
    pending.sort_unstable();
    pending.dedup();
    CollectedReleases {
        events,
        pending,
        max_gap,
    }
}
