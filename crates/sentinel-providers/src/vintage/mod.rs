//! # Vintage segments (SPEC-0028 §4.6, P-16)
//!
//! Sources without a vintage API (BCB SGS and Focus, IBGE SIDRA, PTAX, brapi, COTAHIST)
//! are recaptured over and over. Stamping every capture as a new vintage would make an
//! identical recapture look like a revision. [`fold_capture`] instead folds a capture
//! into the **open segments** of a series: one segment per run of an unchanged value,
//! with `first_seen` / `last_seen` bounds and a [`KnownAtBasis`].
//!
//! The fold is pure and deterministic. Persistence (the `first_seen`, `last_seen` and
//! `known_at_basis` columns and an upsert that applies [`SegmentDelta`]) is storage's job
//! (cross-spec request X-03); until core's `MacroObservation` gains `known_at_basis`
//! (X-02), the basis travels in [`VintageSegment`].
//!
//! ## Rules (per capture row, SPEC-0028 §4.6.2)
//!
//! 1. A row whose value is `None` is skipped; a date absent from the capture is unchanged.
//! 2. With an open segment and `captured_at < open.last_seen`: [`SegmentDelta::Ignored`].
//! 3. Same value (relative tolerance [`VALUE_REL_TOL`]) and same `is_preliminary`:
//!    [`SegmentDelta::Extend`], reusing the `vintage_id`. An identical recapture never
//!    creates a vintage.
//! 4. Otherwise `Close { realtime_end = new.known_at }` then `New`.
//! 5. `New`: `known_at = official_known_at(date)` with basis `Official` when that instant
//!    is at or before the capture, at most [`RELEASE_GAP_DAYS`] earlier, and the date has
//!    no earlier segment; otherwise `known_at = captured_at` with basis `Fetch`.
//!
//! The fold sees only the open segments it is given, so "an earlier segment" means an
//! open segment for that date.

use std::collections::HashMap;

use jiff::civil::Date;
use jiff::Timestamp;

use crate::official::clock::capture_vintage_string;

/// Relative tolerance under which two values are equal:
/// `|a − b| ≤ VALUE_REL_TOL × max(1, |a|, |b|)`.
pub const VALUE_REL_TOL: f64 = 1e-9;

/// Maximum gap between an official release instant and the capture for the release to
/// be used as `known_at` (Owner Question Q4, resolved: 35 days).
pub const RELEASE_GAP_DAYS: i64 = 35;

/// How a segment's `known_at` was established.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum KnownAtBasis {
    /// A publication instant stated by the source (release calendar, bulletin time,
    /// ALFRED `realtime_start`).
    Official,
    /// The first capture of the value (an upper bound on its publication).
    Fetch,
}

impl KnownAtBasis {
    /// Stable lower-case name (`"official"` / `"fetch"`).
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Official => "official",
            Self::Fetch => "fetch",
        }
    }
}

/// One run of an unchanged value of one observation date.
#[derive(Debug, Clone, PartialEq)]
pub struct VintageSegment {
    /// Canonical series id.
    pub series_id: String,
    /// Economic reference date.
    pub observation_date: Date,
    /// Value of the run.
    pub value: f64,
    /// Whether the source flagged the value as preliminary.
    pub is_preliminary: bool,
    /// Official instant, or `first_seen` when the basis is `Fetch`.
    pub known_at: Timestamp,
    /// Basis of `known_at`.
    pub known_at_basis: KnownAtBasis,
    /// First capture that saw the value.
    pub first_seen: Timestamp,
    /// Last capture that saw the value.
    pub last_seen: Timestamp,
    /// Exclusive end of validity; `None` while the segment is open.
    pub realtime_end: Option<Timestamp>,
    /// `<prefix>-<known_at>-<sha256(date|value)>` (the `capture_vintage` format).
    pub vintage_id: String,
}

/// One capture of a series.
pub struct Capture<'a> {
    /// Canonical series id stamped on new segments.
    pub series_id: &'a str,
    /// `capture_vintage` prefix for new segments (for example `bcb-sgs-432`).
    pub vintage_prefix: &'a str,
    /// Capture instant.
    pub captured_at: Timestamp,
    /// `(observation_date, value, is_preliminary)`; `None` marks a missing value.
    pub rows: &'a [(Date, Option<f64>, bool)],
    /// Official publication instant of a date, when the source has one (PTAX bulletin,
    /// IBGE release calendar); `|_| None` otherwise.
    pub official_known_at: &'a dyn Fn(Date) -> Option<Timestamp>,
}

impl std::fmt::Debug for Capture<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Capture")
            .field("series_id", &self.series_id)
            .field("captured_at", &self.captured_at)
            .field("rows", &self.rows.len())
            .finish_non_exhaustive()
    }
}

/// A change to apply to the stored segments.
#[derive(Debug, Clone, PartialEq)]
pub enum SegmentDelta {
    /// A new open segment.
    New(VintageSegment),
    /// The open segment saw the same value again.
    Extend {
        /// Observation date of the segment.
        observation_date: Date,
        /// Unchanged vintage id.
        vintage_id: String,
        /// New `last_seen`.
        last_seen: Timestamp,
    },
    /// The open segment ends.
    Close {
        /// Observation date of the segment.
        observation_date: Date,
        /// Vintage id of the closed segment.
        vintage_id: String,
        /// Exclusive end (the `known_at` of the segment replacing it).
        realtime_end: Timestamp,
    },
    /// An out-of-order capture (older than the open segment's `last_seen`).
    Ignored {
        /// Observation date of the ignored row.
        observation_date: Date,
    },
}

impl SegmentDelta {
    /// Observation date the delta applies to.
    #[must_use]
    pub fn observation_date(&self) -> Date {
        match self {
            Self::New(s) => s.observation_date,
            Self::Extend {
                observation_date, ..
            }
            | Self::Close {
                observation_date, ..
            }
            | Self::Ignored { observation_date } => *observation_date,
        }
    }
}

/// Whether two values are equal under [`VALUE_REL_TOL`].
#[must_use]
pub fn values_equal(a: f64, b: f64) -> bool {
    (a - b).abs() <= VALUE_REL_TOL * 1f64.max(a.abs()).max(b.abs())
}

const SECONDS_PER_DAY: i64 = 86_400;

fn new_segment(
    capture: &Capture<'_>,
    date: Date,
    value: f64,
    is_preliminary: bool,
    has_earlier: bool,
) -> VintageSegment {
    let at = capture.captured_at;
    let official = if has_earlier {
        None
    } else {
        (capture.official_known_at)(date).filter(|r| {
            let gap = at.as_second() - r.as_second();
            *r <= at && gap <= RELEASE_GAP_DAYS * SECONDS_PER_DAY
        })
    };
    let (known_at, known_at_basis) = match official {
        Some(r) => (r, KnownAtBasis::Official),
        None => (at, KnownAtBasis::Fetch),
    };
    VintageSegment {
        series_id: capture.series_id.to_owned(),
        observation_date: date,
        value,
        is_preliminary,
        known_at,
        known_at_basis,
        first_seen: at,
        last_seen: at,
        realtime_end: None,
        vintage_id: capture_vintage_string(
            capture.vintage_prefix,
            known_at,
            &format!("{date}|{value}"),
        ),
    }
}

/// Folds one capture into the open segments of its series (pure; output sorted by
/// observation date, `Close` before `New`). See the module docs for the rules.
#[must_use]
pub fn fold_capture(open: &[VintageSegment], capture: &Capture<'_>) -> Vec<SegmentDelta> {
    // Latest open segment per date.
    let mut by_date: HashMap<Date, &VintageSegment> = HashMap::with_capacity(open.len());
    for seg in open.iter().filter(|s| s.realtime_end.is_none()) {
        by_date
            .entry(seg.observation_date)
            .and_modify(|cur| {
                if seg.first_seen > cur.first_seen {
                    *cur = seg;
                }
            })
            .or_insert(seg);
    }
    // Rows sorted by date; the first row of a duplicated date wins.
    let mut rows: Vec<&(Date, Option<f64>, bool)> = capture.rows.iter().collect();
    rows.sort_by_key(|r| r.0);
    rows.dedup_by_key(|r| r.0);

    let at = capture.captured_at;
    let mut out = Vec::with_capacity(rows.len());
    for &&(date, value, is_preliminary) in &rows {
        let Some(value) = value else { continue };
        match by_date.get(&date) {
            Some(seg) if at < seg.last_seen => {
                out.push(SegmentDelta::Ignored {
                    observation_date: date,
                });
            }
            Some(seg) if values_equal(seg.value, value) && seg.is_preliminary == is_preliminary => {
                out.push(SegmentDelta::Extend {
                    observation_date: date,
                    vintage_id: seg.vintage_id.clone(),
                    last_seen: at,
                });
            }
            Some(seg) => {
                let new = new_segment(capture, date, value, is_preliminary, true);
                out.push(SegmentDelta::Close {
                    observation_date: date,
                    vintage_id: seg.vintage_id.clone(),
                    realtime_end: new.known_at,
                });
                out.push(SegmentDelta::New(new));
            }
            None => out.push(SegmentDelta::New(new_segment(
                capture,
                date,
                value,
                is_preliminary,
                false,
            ))),
        }
    }
    out
}

/// Applies deltas to an in-memory segment list (reference semantics for storage's
/// upsert and for tests): `New` appends, `Extend` moves `last_seen`, `Close` sets
/// `realtime_end`, `Ignored` changes nothing.
pub fn apply_deltas(segments: &mut Vec<VintageSegment>, deltas: &[SegmentDelta]) {
    for delta in deltas {
        match delta {
            SegmentDelta::New(seg) => segments.push(seg.clone()),
            SegmentDelta::Extend {
                observation_date,
                vintage_id,
                last_seen,
            } => {
                if let Some(seg) = segments.iter_mut().find(|s| {
                    s.observation_date == *observation_date
                        && s.vintage_id == *vintage_id
                        && s.realtime_end.is_none()
                }) {
                    seg.last_seen = *last_seen;
                }
            }
            SegmentDelta::Close {
                observation_date,
                vintage_id,
                realtime_end,
            } => {
                if let Some(seg) = segments.iter_mut().find(|s| {
                    s.observation_date == *observation_date
                        && s.vintage_id == *vintage_id
                        && s.realtime_end.is_none()
                }) {
                    seg.realtime_end = Some(*realtime_end);
                }
            }
            SegmentDelta::Ignored { .. } => {}
        }
    }
}

/// The open segments of a list (the input of the next [`fold_capture`]).
#[must_use]
pub fn open_segments(segments: &[VintageSegment]) -> Vec<VintageSegment> {
    segments
        .iter()
        .filter(|s| s.realtime_end.is_none())
        .cloned()
        .collect()
}
