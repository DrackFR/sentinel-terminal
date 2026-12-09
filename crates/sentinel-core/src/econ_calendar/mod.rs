//! Official economic release calendars: the lean SPEC-0031 subset of vertical slice 3.
//!
//! Implemented here: the §4.2 schedule precision ([`ScheduledFor`]), the §4.3 event row
//! ([`ReleaseEventVersion`] and its parts), the §4.6.1 Arrow contract ([`arrow`]), the
//! §4.7.1 IBGE key derivation ([`ibge`]) and the §4.5 reads `display_state` and
//! `revision_marker` ([`pit`]). Not implemented in this slice: snapshot diffing (§4.4),
//! the surprise rule (§4.6), freshness (§4.6.1 first bullet) and the source adapters.
//!
//! Pure and deterministic: no hashing (core has no `sha2`, §4.1). Where SPEC-0031 asks
//! for a SHA-256 (the IBGE key, the content hash that drives versioning), core supplies
//! the frozen canonical bytes and the caller hashes them.

pub mod arrow;
pub mod ibge;
pub mod pit;

use std::fmt;

use jiff::civil::{Date, DateTime};
use jiff::tz::Offset;
use jiff::{SignedDuration, Timestamp};

use crate::bitemporal::{validate_key, SeriesId, VintageId};
use crate::error::CoreError;
use crate::provider::ProviderId;

pub use crate::macro_catalog::MacroRegion as CalendarRegion;

pub use arrow::econ_calendar_stored_schema;
pub use arrow::{econ_calendar_arrow_schema, to_record_batch};
pub use ibge::{ibge_event_id, ibge_key_material, IBGE_SCOPE};
pub use pit::{
    count_revisions, display_state, revision_marker, DisplayState, PublicationEvidence,
    ReleaseObservationLink, RevisionCount, RevisionMarker,
};

fn invalid(kind: &'static str, reason: &'static str) -> CoreError {
    CoreError::identifier(kind, reason)
}

/// Validated IANA zone name (`America/Sao_Paulo`, `America/New_York`, `UTC`):
/// 1..=64 bytes of `[A-Za-z0-9/_+-]`. Core stores it and never resolves it (§4.2).
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct TzName(String);

impl TzName {
    /// # Errors
    /// [`CoreError::InvalidIdentifier`] outside the allowed shape.
    pub fn new(value: impl Into<String>) -> Result<Self, CoreError> {
        let value = value.into();
        if value.is_empty()
            || value.len() > 64
            || !value
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'/' | b'_' | b'+' | b'-'))
        {
            return Err(invalid("TzName", "must be 1-64 bytes of [A-Za-z0-9/_+-]"));
        }
        Ok(Self(value))
    }

    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// Source precision of a schedule (§4.2).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
#[non_exhaustive]
pub enum SchedulePrecision {
    /// A stated instant (UTC, or zoned with seconds).
    Instant,
    /// A zoned wall time to the minute.
    Minute,
    /// A date only ("time TBA").
    Day,
}

impl SchedulePrecision {
    /// Arrow literal: `instant`, `minute`, `day`.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Instant => "instant",
            Self::Minute => "minute",
            Self::Day => "day",
        }
    }

    /// Display order inside one instant: date-only rows lead their day (§4.2).
    #[must_use]
    pub const fn rank(self) -> u8 {
        match self {
            Self::Day => 0,
            Self::Minute => 1,
            Self::Instant => 2,
        }
    }
}

/// When a release is scheduled, with explicit precision (§4.2).
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum ScheduledFor {
    /// The source states an absolute instant.
    UtcInstant { at: Timestamp },
    /// The source states a civil wall time in a named zone; `at` and
    /// `utc_offset_seconds` were computed by the adapter (DST-aware, ambiguity rejected).
    ZonedWallTime {
        local: DateTime,
        tz: TzName,
        at: Timestamp,
        utc_offset_seconds: i32,
        precision: SchedulePrecision,
    },
    /// The source states only a day: `[window_start, window_end)` is that civil day in `tz`.
    DateOnly {
        date: Date,
        tz: TzName,
        window_start: Timestamp,
        window_end: Timestamp,
    },
}

impl ScheduledFor {
    /// Checks the §4.2 invariants.
    ///
    /// # Errors
    /// [`CoreError::InvalidIdentifier`] when a zoned instant does not equal its wall
    /// time minus its offset, an offset exceeds 18 h, a zoned row claims `Day`
    /// precision, or a date-only window is not 23, 24 or 25 hours long.
    pub fn validate(&self) -> Result<(), CoreError> {
        match self {
            Self::UtcInstant { .. } => Ok(()),
            Self::ZonedWallTime {
                local,
                at,
                utc_offset_seconds,
                precision,
                ..
            } => {
                if utc_offset_seconds.unsigned_abs() > 18 * 3_600 {
                    return Err(invalid("ScheduledFor", "UTC offset beyond 18 hours"));
                }
                if *precision == SchedulePrecision::Day {
                    return Err(invalid("ScheduledFor", "day precision is date-only"));
                }
                let offset = Offset::from_seconds(*utc_offset_seconds)
                    .map_err(|_| invalid("ScheduledFor", "invalid UTC offset"))?;
                let expected = offset
                    .to_timestamp(*local)
                    .map_err(|_| invalid("ScheduledFor", "wall time out of range"))?;
                if expected != *at {
                    return Err(invalid(
                        "ScheduledFor",
                        "instant differs from wall time minus offset",
                    ));
                }
                Ok(())
            }
            Self::DateOnly {
                window_start,
                window_end,
                ..
            } => {
                let length = window_end.duration_since(*window_start);
                let hours = [23, 24, 25].map(SignedDuration::from_hours);
                if hours.contains(&length) {
                    Ok(())
                } else {
                    Err(invalid(
                        "ScheduledFor",
                        "date-only window must be 23, 24 or 25 hours",
                    ))
                }
            }
        }
    }

    /// `at`, or `window_start` for a date-only row (§4.2).
    #[must_use]
    pub fn sort_instant(&self) -> Timestamp {
        match self {
            Self::UtcInstant { at } | Self::ZonedWallTime { at, .. } => *at,
            Self::DateOnly { window_start, .. } => *window_start,
        }
    }

    /// The source precision.
    #[must_use]
    pub fn precision(&self) -> SchedulePrecision {
        match self {
            Self::UtcInstant { .. } => SchedulePrecision::Instant,
            Self::ZonedWallTime { precision, .. } => *precision,
            Self::DateOnly { .. } => SchedulePrecision::Day,
        }
    }
}

/// Kind of release (§4.3).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum ReleaseKind {
    IndicatorRelease,
    PolicyDecision,
    PolicyMinutes,
    Other,
}

impl ReleaseKind {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::IndicatorRelease => "indicator_release",
            Self::PolicyDecision => "policy_decision",
            Self::PolicyMinutes => "policy_minutes",
            Self::Other => "other",
        }
    }
}

/// How stable the event key is (§4.3).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum KeyStrength {
    /// iCalendar `UID`, curated `id`.
    SourceStable,
    /// FRED per-release date, IBGE product/reference/schedule.
    Derived,
}

impl KeyStrength {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::SourceStable => "source_stable",
            Self::Derived => "derived",
        }
    }
}

/// Calendar scope within a source: 1..=64 ASCII bytes of `[a-z0-9_:-]` (§4.4).
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct CalendarScope(String);

impl CalendarScope {
    /// # Errors
    /// [`CoreError::InvalidIdentifier`] outside the allowed shape.
    pub fn new(value: impl Into<String>) -> Result<Self, CoreError> {
        let value = value.into();
        if value.is_empty()
            || value.len() > 64
            || !value.bytes().all(|b| {
                b.is_ascii_lowercase() || b.is_ascii_digit() || matches!(b, b'_' | b':' | b'-')
            })
        {
            return Err(invalid(
                "CalendarScope",
                "must be 1-64 bytes of [a-z0-9_:-]",
            ));
        }
        Ok(Self(value))
    }

    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for CalendarScope {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

/// Identity of one release event within `(source_provider, scope)` (§4.3).
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct ReleaseEventKey {
    pub source_provider: ProviderId,
    pub scope: CalendarScope,
    /// 1..=128 bytes, no whitespace or control characters.
    pub source_event_id: String,
    pub strength: KeyStrength,
}

impl PartialOrd for KeyStrength {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for KeyStrength {
    fn cmp(&self, other: &Self) -> std::cmp::Ordering {
        self.as_str().cmp(other.as_str())
    }
}

impl ReleaseEventKey {
    /// # Errors
    /// [`CoreError::InvalidIdentifier`] for a malformed `source_event_id`.
    pub fn validate(&self) -> Result<(), CoreError> {
        validate_key("ReleaseEventKey", &self.source_event_id, 128)
    }
}

/// Inclusive reference period, `start <= end` (§4.3).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct ReferencePeriod {
    pub start: Date,
    pub end: Date,
}

impl ReferencePeriod {
    /// # Errors
    /// [`CoreError::InvalidIdentifier`] when `start > end`.
    pub fn new(start: Date, end: Date) -> Result<Self, CoreError> {
        if start > end {
            return Err(invalid("ReferencePeriod", "start after end"));
        }
        Ok(Self { start, end })
    }

    #[must_use]
    pub fn contains(&self, day: Date) -> bool {
        self.start <= day && day <= self.end
    }
}

/// Evidence of an explicit cancellation (§4.3).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum CancellationEvidence {
    IcsStatusCancelled,
    CuratedEntry,
}

/// Status stated by the source (§4.3). Absence is never cancellation.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum ReleaseStatus {
    Scheduled,
    /// The source marks the date provisional.
    Tentative,
    /// Only with explicit evidence.
    Cancelled {
        evidence: CancellationEvidence,
    },
}

impl ReleaseStatus {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Scheduled => "scheduled",
            Self::Tentative => "tentative",
            Self::Cancelled { .. } => "cancelled",
        }
    }
}

/// The observed content of an event version; equality drives versioning (§4.3).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReleaseEventContent {
    pub region: CalendarRegion,
    /// 1..=32 bytes, e.g. `IBGE`, `BEA`, `BLS`, `FRB`, `BCB`.
    pub authority: String,
    pub kind: ReleaseKind,
    /// 1..=256 bytes, trimmed, no control characters.
    pub title: String,
    pub reference_period: Option<ReferencePeriod>,
    pub scheduled_for: ScheduledFor,
    pub status: ReleaseStatus,
    /// 0..=16, sorted, deduplicated.
    pub series_links: Vec<SeriesId>,
    /// iCalendar `SEQUENCE`.
    pub source_sequence: Option<u32>,
}

fn put_str(out: &mut Vec<u8>, value: &str) -> Result<(), CoreError> {
    let len = u32::try_from(value.len())
        .map_err(|_| invalid("ReleaseEventContent", "string too long"))?;
    out.extend_from_slice(&len.to_be_bytes());
    out.extend_from_slice(value.as_bytes());
    Ok(())
}

fn put_instant(out: &mut Vec<u8>, at: Timestamp) {
    out.extend_from_slice(&at.as_nanosecond().to_be_bytes());
}

fn put_date(out: &mut Vec<u8>, day: Date) {
    out.extend_from_slice(&day.year().to_be_bytes());
    out.push(day.month().unsigned_abs());
    out.push(day.day().unsigned_abs());
}

impl ReleaseEventContent {
    /// Checks the §4.3 field bounds and the schedule invariants.
    ///
    /// # Errors
    /// [`CoreError::InvalidIdentifier`] on the first violated bound.
    pub fn validate(&self) -> Result<(), CoreError> {
        if self.authority.is_empty()
            || self.authority.len() > 32
            || self.authority.chars().any(char::is_control)
        {
            return Err(invalid(
                "ReleaseEventContent",
                "authority must be 1-32 bytes",
            ));
        }
        if self.title.is_empty()
            || self.title.len() > 256
            || self.title.trim() != self.title
            || self.title.chars().any(char::is_control)
        {
            return Err(invalid(
                "ReleaseEventContent",
                "title must be 1-256 trimmed bytes without control characters",
            ));
        }
        if self.series_links.len() > 16
            || self.series_links.windows(2).any(|pair| pair[0] >= pair[1])
        {
            return Err(invalid(
                "ReleaseEventContent",
                "series_links must be at most 16, sorted and unique",
            ));
        }
        self.scheduled_for.validate()
    }

    /// The frozen canonical encoding of this content. The caller hashes it (SHA-256) to
    /// get the `content_sha256` that decides whether a capture is a new version: equal
    /// content gives equal bytes. Every field in declaration order; strings as `u32`
    /// big-endian length + UTF-8; instants as `i128` big-endian epoch nanoseconds; dates
    /// as `i16` year + month + day; options and enum variants as one tag byte first.
    ///
    /// # Errors
    /// [`CoreError::InvalidIdentifier`] for a string longer than `u32::MAX`.
    pub fn canonical_bytes(&self) -> Result<Vec<u8>, CoreError> {
        let mut out = Vec::with_capacity(256);
        out.extend_from_slice(b"sentinel.econ_calendar.content.v1");
        put_str(&mut out, self.region.arrow_literal())?;
        put_str(&mut out, &self.authority)?;
        put_str(&mut out, self.kind.as_str())?;
        put_str(&mut out, &self.title)?;
        match self.reference_period {
            None => out.push(0),
            Some(period) => {
                out.push(1);
                put_date(&mut out, period.start);
                put_date(&mut out, period.end);
            }
        }
        match &self.scheduled_for {
            ScheduledFor::UtcInstant { at } => {
                out.push(1);
                put_instant(&mut out, *at);
            }
            ScheduledFor::ZonedWallTime {
                local,
                tz,
                at,
                utc_offset_seconds,
                precision,
            } => {
                out.push(2);
                put_str(&mut out, &local.to_string())?;
                put_str(&mut out, tz.as_str())?;
                put_instant(&mut out, *at);
                out.extend_from_slice(&utc_offset_seconds.to_be_bytes());
                put_str(&mut out, precision.as_str())?;
            }
            ScheduledFor::DateOnly {
                date,
                tz,
                window_start,
                window_end,
            } => {
                out.push(3);
                put_date(&mut out, *date);
                put_str(&mut out, tz.as_str())?;
                put_instant(&mut out, *window_start);
                put_instant(&mut out, *window_end);
            }
        }
        put_str(&mut out, self.status.as_str())?;
        if let ReleaseStatus::Cancelled { evidence } = self.status {
            out.push(match evidence {
                CancellationEvidence::IcsStatusCancelled => 1,
                CancellationEvidence::CuratedEntry => 2,
            });
        }
        let links = u32::try_from(self.series_links.len())
            .map_err(|_| invalid("ReleaseEventContent", "too many series links"))?;
        out.extend_from_slice(&links.to_be_bytes());
        for link in &self.series_links {
            put_str(&mut out, link.as_str())?;
        }
        match self.source_sequence {
            None => out.push(0),
            Some(sequence) => {
                out.push(1);
                out.extend_from_slice(&sequence.to_be_bytes());
            }
        }
        Ok(out)
    }
}

/// How `known_at` of a calendar version was obtained (§4.3): always first capture.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum CalendarKnownAtBasis {
    FirstCapture,
}

/// Why a version exists (§4.4). This slice writes `Added` and `Changed` only; the other
/// literals are frozen for the full SPEC-0031 versioning.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum ChangeKind {
    Added,
    Changed,
    Rescheduled { previous: ScheduledFor },
    Cancelled,
    Withdrawn,
}

impl ChangeKind {
    #[must_use]
    pub const fn as_str(&self) -> &'static str {
        match self {
            Self::Added => "added",
            Self::Changed => "changed",
            Self::Rescheduled { .. } => "rescheduled",
            Self::Cancelled => "cancelled",
            Self::Withdrawn => "withdrawn",
        }
    }
}

/// One immutable version of a release event: one stored `econ_calendar` row (§4.3).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReleaseEventVersion {
    pub key: ReleaseEventKey,
    pub content: ReleaseEventContent,
    /// The instant Sentinel first held this version (first capture; never the source's
    /// own stamp nor the caller's `as_of`).
    pub known_at: Timestamp,
    pub change: ChangeKind,
    pub known_at_basis: CalendarKnownAtBasis,
    pub vintage_id: VintageId,
    pub snapshot_id: VintageId,
}

impl ReleaseEventVersion {
    /// Validates the key and the content.
    ///
    /// # Errors
    /// As [`ReleaseEventKey::validate`] and [`ReleaseEventContent::validate`].
    pub fn validate(&self) -> Result<(), CoreError> {
        self.key.validate()?;
        self.content.validate()
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
pub(crate) mod tests {
    use jiff::civil::date;

    use super::*;

    pub(crate) fn at(s: &str) -> Timestamp {
        s.parse().unwrap()
    }

    pub(crate) fn sao_paulo_9am(day: Date) -> ScheduledFor {
        let local = day.at(9, 0, 0, 0);
        ScheduledFor::ZonedWallTime {
            local,
            tz: TzName::new("America/Sao_Paulo").unwrap(),
            at: Offset::from_seconds(-3 * 3_600)
                .unwrap()
                .to_timestamp(local)
                .unwrap(),
            utc_offset_seconds: -3 * 3_600,
            precision: SchedulePrecision::Minute,
        }
    }

    pub(crate) fn ipca_event(known_at: &str, link: Option<&str>) -> ReleaseEventVersion {
        ReleaseEventVersion {
            key: ReleaseEventKey {
                source_provider: ProviderId::new("ibge").unwrap(),
                scope: CalendarScope::new("feed").unwrap(),
                source_event_id: "ibge:0123456789abcdef0123456789abcdef".to_owned(),
                strength: KeyStrength::Derived,
            },
            content: ReleaseEventContent {
                region: CalendarRegion::Br,
                authority: "IBGE".to_owned(),
                kind: ReleaseKind::IndicatorRelease,
                title: "IPCA".to_owned(),
                reference_period: Some(
                    ReferencePeriod::new(date(2027, 1, 1), date(2027, 1, 31)).unwrap(),
                ),
                scheduled_for: sao_paulo_9am(date(2027, 2, 10)),
                status: ReleaseStatus::Scheduled,
                series_links: link
                    .map(|id| vec![SeriesId::new(id).unwrap()])
                    .unwrap_or_default(),
                source_sequence: None,
            },
            known_at: at(known_at),
            change: ChangeKind::Added,
            known_at_basis: CalendarKnownAtBasis::FirstCapture,
            vintage_id: VintageId::new("ecal:ibge:1:abc").unwrap(),
            snapshot_id: VintageId::new("ecal:ibge:1:snap").unwrap(),
        }
    }

    #[test]
    fn schedule_invariants_hold() {
        let ok = sao_paulo_9am(date(2027, 2, 10));
        assert!(ok.validate().is_ok());
        assert_eq!(ok.sort_instant(), at("2027-02-10T12:00:00Z"));
        let ScheduledFor::ZonedWallTime {
            local,
            tz,
            utc_offset_seconds,
            ..
        } = ok.clone()
        else {
            unreachable!()
        };
        let off_by_one = ScheduledFor::ZonedWallTime {
            local,
            tz: tz.clone(),
            at: at("2027-02-10T12:00:01Z"),
            utc_offset_seconds,
            precision: SchedulePrecision::Minute,
        };
        assert!(off_by_one.validate().is_err());
        let day_precision = ScheduledFor::ZonedWallTime {
            local,
            tz: tz.clone(),
            at: at("2027-02-10T12:00:00Z"),
            utc_offset_seconds,
            precision: SchedulePrecision::Day,
        };
        assert!(day_precision.validate().is_err());
        for (end, valid) in [
            ("2027-02-11T03:00:00Z", true),
            ("2027-02-11T02:00:00Z", true),
            ("2027-02-11T04:00:00Z", true),
            ("2027-02-11T05:00:00Z", false),
            ("2027-02-10T03:00:00Z", false),
        ] {
            let row = ScheduledFor::DateOnly {
                date: date(2027, 2, 10),
                tz: tz.clone(),
                window_start: at("2027-02-10T03:00:00Z"),
                window_end: at(end),
            };
            assert_eq!(row.validate().is_ok(), valid, "{end}");
            assert_eq!(row.precision(), SchedulePrecision::Day);
        }
        assert!(TzName::new("America/Sao Paulo").is_err());
        assert!(CalendarScope::new("Feed").is_err());
        assert!(ReferencePeriod::new(date(2027, 2, 1), date(2027, 1, 1)).is_err());
    }

    #[test]
    fn canonical_content_bytes_track_content_equality() {
        let a = ipca_event("2027-01-05T10:00:00Z", None);
        let mut b = ipca_event("2027-01-20T10:00:00Z", None);
        // known_at, vintage and change are not content.
        b.change = ChangeKind::Changed;
        assert_eq!(
            a.content.canonical_bytes().unwrap(),
            b.content.canonical_bytes().unwrap()
        );
        b.content.status = ReleaseStatus::Tentative;
        assert_ne!(
            a.content.canonical_bytes().unwrap(),
            b.content.canonical_bytes().unwrap()
        );
        assert!(a.validate().is_ok());
        let mut bad = a.clone();
        bad.content.series_links = vec![SeriesId::new("b").unwrap(), SeriesId::new("a").unwrap()];
        assert!(bad.validate().is_err());
    }
}
