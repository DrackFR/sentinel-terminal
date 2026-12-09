//! SPEC-0031 §4.5: publication evidence, display state and revision markers (Rule D3).
//!
//! Every function reads only what was knowable at `as_of` and never mutates its input.
//! A past schedule alone never yields `Released`.

use jiff::civil::Date;
use jiff::Timestamp;

use super::{ChangeKind, ReleaseEventKey, ReleaseEventVersion, ReleaseStatus};
use crate::bitemporal::{MacroObservation, SeriesId, VintageId};

/// Why an event counts as released (§4.5).
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum PublicationEvidence {
    /// The earliest visible non-preliminary vintage of a linked series for the event's
    /// reference period. The actual publication is at or before `observed_known_at`
    /// (an upper bound, never exact publication evidence by itself).
    FirstObservation {
        series_id: SeriesId,
        observed_known_at: Timestamp,
        vintage_id: VintageId,
    },
}

/// What `ECAL` shows for one event at `as_of` (§4.5).
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum DisplayState {
    Upcoming,
    DueUnconfirmed,
    Released(PublicationEvidence),
    Tentative,
    Rescheduled,
    Cancelled,
    Withdrawn,
}

/// An explicit link from an event to the observation that publishes it (§4.5).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReleaseObservationLink {
    pub event: ReleaseEventKey,
    pub series_id: SeriesId,
    pub observation_date: Date,
    /// When the link itself became known.
    pub known_at: Timestamp,
}

/// The publication evidence of `ev` at `as_of`, if any (§4.5 rules):
/// - the link names this event, its series is in `series_links`, and both the event and
///   the link have `known_at <= as_of`; with a reference period, it contains the date;
/// - the first print is the non-preliminary vintage of `(series, date)` with the smallest
///   `(known_at, vintage_id)` among `known_at <= as_of` (`realtime_end` ignored, so a
///   later revision never hides it);
/// - a first print known before the scheduled start cannot evidence this event.
fn evidence(
    ev: &ReleaseEventVersion,
    link: Option<&ReleaseObservationLink>,
    obs: &[MacroObservation],
    as_of: Timestamp,
) -> Option<PublicationEvidence> {
    let link = link?;
    if link.event != ev.key
        || ev.known_at > as_of
        || link.known_at > as_of
        || !ev.content.series_links.contains(&link.series_id)
        || ev
            .content
            .reference_period
            .is_some_and(|period| !period.contains(link.observation_date))
    {
        return None;
    }
    let first = obs
        .iter()
        .filter(|o| {
            o.series_id == link.series_id
                && o.observation_date == link.observation_date
                && !o.is_preliminary
                && o.known_at <= as_of
        })
        .min_by(|a, b| (a.known_at, &a.vintage_id).cmp(&(b.known_at, &b.vintage_id)))?;
    if first.known_at < ev.content.scheduled_for.sort_instant() {
        return None;
    }
    Some(PublicationEvidence::FirstObservation {
        series_id: first.series_id.clone(),
        observed_known_at: first.known_at,
        vintage_id: first.vintage_id.clone(),
    })
}

/// The display state of `ev` at `as_of` (§4.5). Precedence: `Cancelled`/`Withdrawn`,
/// then `Released` (evidence visible at `as_of`), then `Rescheduled`, `Tentative`,
/// `Upcoming` (schedule start after `as_of`), otherwise `DueUnconfirmed`.
#[must_use]
pub fn display_state(
    ev: &ReleaseEventVersion,
    link: Option<&ReleaseObservationLink>,
    obs: &[MacroObservation],
    as_of: Timestamp,
) -> DisplayState {
    if matches!(ev.content.status, ReleaseStatus::Cancelled { .. })
        || ev.change == ChangeKind::Cancelled
    {
        return DisplayState::Cancelled;
    }
    if ev.change == ChangeKind::Withdrawn {
        return DisplayState::Withdrawn;
    }
    if let Some(found) = evidence(ev, link, obs, as_of) {
        return DisplayState::Released(found);
    }
    if matches!(ev.change, ChangeKind::Rescheduled { .. }) {
        return DisplayState::Rescheduled;
    }
    if ev.content.status == ReleaseStatus::Tentative {
        return DisplayState::Tentative;
    }
    if ev.content.scheduled_for.sort_instant() > as_of {
        DisplayState::Upcoming
    } else {
        DisplayState::DueUnconfirmed
    }
}

/// First print or revised, for one `(series, observation_date)` at `as_of` (§4.5).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum RevisionMarker {
    /// No non-preliminary vintage is visible.
    NotReleased,
    FirstPrint,
    /// `revisions` value changes after the first print; `latest_known_at` is the
    /// `known_at` of the latest one.
    Revised {
        revisions: u16,
        latest_known_at: Timestamp,
    },
}

/// The revision marker of `(series, observation_date)` at `as_of` (§4.5): only vintages
/// with `known_at <= as_of`, ordered by `(known_at, vintage_id)`; preliminary vintages
/// before the first non-preliminary print are excluded; a vintage counts as a revision
/// only when `value.to_bits()` differs from the previous counted vintage, so an
/// identical re-capture is **not** a revision. The input is never mutated.
#[must_use]
pub fn revision_marker(
    obs: &[MacroObservation],
    series: &SeriesId,
    observation_date: Date,
    as_of: Timestamp,
) -> RevisionMarker {
    let mut visible: Vec<&MacroObservation> = obs
        .iter()
        .filter(|o| {
            &o.series_id == series && o.observation_date == observation_date && o.known_at <= as_of
        })
        .collect();
    visible.sort_by(|a, b| (a.known_at, &a.vintage_id).cmp(&(b.known_at, &b.vintage_id)));
    let history: Vec<(bool, f64)> = visible
        .iter()
        .map(|o| (o.is_preliminary, o.value))
        .collect();
    let Some(count) = count_revisions(&history) else {
        return RevisionMarker::NotReleased;
    };
    match count.latest_revision {
        None => RevisionMarker::FirstPrint,
        Some(index) => RevisionMarker::Revised {
            revisions: count.revisions,
            latest_known_at: visible[index].known_at,
        },
    }
}

/// The §4.5 revision count of one `(series, observation_date)` history.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RevisionCount {
    /// Index of the first non-preliminary vintage (the first print).
    pub first_print: usize,
    /// Value changes (`f64::to_bits`) after the first print.
    pub revisions: u16,
    /// Index of the latest vintage that changed the value, if any.
    pub latest_revision: Option<usize>,
}

/// The §4.5 rule over one `(series, observation_date)` history of `(is_preliminary,
/// value)` pairs, **already** limited to `known_at <= as_of` and ordered by `(known_at,
/// vintage_id)`: preliminary vintages before the first non-preliminary one are skipped,
/// and a vintage is a revision only when its value bits differ from the previous
/// vintage's. `None` when no non-preliminary vintage exists. Shared by
/// [`revision_marker`] and the storage monitor reader.
#[must_use]
pub fn count_revisions(history: &[(bool, f64)]) -> Option<RevisionCount> {
    let first_print = history.iter().position(|(preliminary, _)| !preliminary)?;
    let mut previous = history[first_print].1.to_bits();
    let mut revisions: u16 = 0;
    let mut latest_revision = None;
    for (index, (_, value)) in history.iter().enumerate().skip(first_print + 1) {
        let bits = value.to_bits();
        if bits != previous {
            revisions = revisions.saturating_add(1);
            latest_revision = Some(index);
        }
        previous = bits;
    }
    Some(RevisionCount {
        first_print,
        revisions,
        latest_revision,
    })
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use jiff::civil::date;

    use super::super::tests::{at, ipca_event};
    use super::*;
    use crate::econ_calendar::{ReleaseStatus, ScheduledFor};
    use crate::provider::ProviderId;

    const IPCA: &str = "ibge.sidra.1737.63";

    fn vintage(known: &str, id: &str, value: f64, preliminary: bool) -> MacroObservation {
        MacroObservation {
            series_id: SeriesId::new(IPCA).unwrap(),
            observation_date: date(2027, 1, 1),
            known_at: at(known),
            realtime_end: None,
            vintage_id: VintageId::new(id).unwrap(),
            value,
            is_preliminary: preliminary,
            source_provider: ProviderId::new("ibge").unwrap(),
            snapshot_sha256: None,
        }
    }

    fn link(ev: &ReleaseEventVersion, known: &str) -> ReleaseObservationLink {
        ReleaseObservationLink {
            event: ev.key.clone(),
            series_id: SeriesId::new(IPCA).unwrap(),
            observation_date: date(2027, 1, 1),
            known_at: at(known),
        }
    }

    /// Brief PR1 test: a past date without a link is never `Released`.
    #[test]
    fn past_date_without_link_is_never_released() {
        let ev = ipca_event("2027-01-05T10:00:00Z", Some(IPCA));
        let obs = [vintage("2027-02-10T12:00:00Z", "ibge-off-1", 0.4, false)];
        let after = at("2027-03-01T00:00:00Z");
        // No link: due, never released, even with a matching observation stored.
        assert_eq!(
            display_state(&ev, None, &obs, after),
            DisplayState::DueUnconfirmed
        );
        // Before the schedule: upcoming.
        assert_eq!(
            display_state(&ev, None, &obs, at("2027-02-10T11:59:59Z")),
            DisplayState::Upcoming
        );
        // With the link, released, evidenced by the first print.
        let l = link(&ev, "2027-01-05T10:00:00Z");
        assert_eq!(
            display_state(&ev, Some(&l), &obs, after),
            DisplayState::Released(PublicationEvidence::FirstObservation {
                series_id: SeriesId::new(IPCA).unwrap(),
                observed_known_at: at("2027-02-10T12:00:00Z"),
                vintage_id: VintageId::new("ibge-off-1").unwrap(),
            })
        );
        // The evidence is not visible yet one nanosecond before it is known.
        assert_eq!(
            display_state(&ev, Some(&l), &obs, at("2027-02-10T11:59:59.999999999Z")),
            DisplayState::Upcoming
        );
        // Link known after as_of, link to another event, series not linked by the event,
        // date outside the reference period, only a preliminary vintage: never released.
        let late = link(&ev, "2027-02-20T00:00:00Z");
        assert_eq!(
            display_state(&ev, Some(&late), &obs, at("2027-02-15T00:00:00Z")),
            DisplayState::DueUnconfirmed
        );
        let mut other = l.clone();
        other.event.source_event_id = "ibge:ffffffffffffffffffffffffffffffff".to_owned();
        assert_eq!(
            display_state(&ev, Some(&other), &obs, after),
            DisplayState::DueUnconfirmed
        );
        let unlinked = ipca_event("2027-01-05T10:00:00Z", None);
        assert_eq!(
            display_state(
                &unlinked,
                Some(&link(&unlinked, "2027-01-05T10:00:00Z")),
                &obs,
                after
            ),
            DisplayState::DueUnconfirmed
        );
        let mut outside = l.clone();
        outside.observation_date = date(2026, 12, 1);
        assert_eq!(
            display_state(&ev, Some(&outside), &obs, after),
            DisplayState::DueUnconfirmed
        );
        let preliminary = [vintage("2027-02-10T12:00:00Z", "p", 0.4, true)];
        assert_eq!(
            display_state(&ev, Some(&l), &preliminary, after),
            DisplayState::DueUnconfirmed
        );
        // A first print known before the schedule cannot evidence this event.
        let early = [vintage("2027-02-09T12:00:00Z", "early", 0.4, false)];
        assert_eq!(
            display_state(&ev, Some(&l), &early, after),
            DisplayState::DueUnconfirmed
        );
        // An event version known after as_of has no evidence either.
        let future_event = ipca_event("2027-02-20T00:00:00Z", Some(IPCA));
        assert_eq!(
            display_state(
                &future_event,
                Some(&link(&future_event, "2027-01-05T10:00:00Z")),
                &obs,
                at("2027-02-15T00:00:00Z")
            ),
            DisplayState::DueUnconfirmed
        );
    }

    #[test]
    fn display_state_precedence() {
        let mut ev = ipca_event("2027-01-05T10:00:00Z", Some(IPCA));
        let obs = [vintage("2027-02-10T12:00:00Z", "v1", 0.4, false)];
        let l = link(&ev, "2027-01-05T10:00:00Z");
        let after = at("2027-03-01T00:00:00Z");
        ev.content.status = ReleaseStatus::Tentative;
        assert!(matches!(
            display_state(&ev, Some(&l), &obs, after),
            DisplayState::Released(_)
        ));
        assert_eq!(
            display_state(&ev, None, &obs, after),
            DisplayState::Tentative
        );
        ev.change = ChangeKind::Rescheduled {
            previous: ScheduledFor::UtcInstant {
                at: at("2027-02-09T12:00:00Z"),
            },
        };
        assert_eq!(
            display_state(&ev, None, &obs, after),
            DisplayState::Rescheduled
        );
        ev.change = ChangeKind::Withdrawn;
        assert_eq!(
            display_state(&ev, Some(&l), &obs, after),
            DisplayState::Withdrawn
        );
        ev.change = ChangeKind::Added;
        ev.content.status = ReleaseStatus::Cancelled {
            evidence: crate::econ_calendar::CancellationEvidence::CuratedEntry,
        };
        assert_eq!(
            display_state(&ev, Some(&l), &obs, after),
            DisplayState::Cancelled
        );
    }

    /// Brief PR1 test: `revision_marker` ignores identical re-captures.
    #[test]
    fn revision_marker_ignores_identical_recaptures() {
        let series = SeriesId::new(IPCA).unwrap();
        let day = date(2027, 1, 1);
        let obs = vec![
            vintage("2027-02-09T12:00:00Z", "a-prelim", 0.30, true),
            vintage("2027-02-10T12:00:00Z", "b-first", 0.40, false),
            // Re-captures with identical value bits (new vintage ids, later known_at).
            vintage("2027-02-11T12:00:00Z", "c-recap", 0.40, false),
            vintage("2027-02-12T12:00:00Z", "d-recap", 0.40, true),
            vintage("2027-03-10T12:00:00Z", "e-revised", 0.45, false),
            vintage("2027-03-11T12:00:00Z", "f-recap", 0.45, false),
        ];
        let before = obs.clone();
        assert_eq!(
            revision_marker(&obs, &series, day, at("2027-02-09T12:00:00Z")),
            RevisionMarker::NotReleased
        );
        assert_eq!(
            revision_marker(&obs, &series, day, at("2027-02-10T12:00:00Z")),
            RevisionMarker::FirstPrint
        );
        // The preliminary 0.30 -> final 0.40 is not a revision; re-captures are not either.
        assert_eq!(
            revision_marker(&obs, &series, day, at("2027-03-01T00:00:00Z")),
            RevisionMarker::FirstPrint
        );
        assert_eq!(
            revision_marker(&obs, &series, day, at("2027-04-01T00:00:00Z")),
            RevisionMarker::Revised {
                revisions: 1,
                latest_known_at: at("2027-03-10T12:00:00Z"),
            }
        );
        // -0.0 and 0.0 differ in bits: a revision under the to_bits rule.
        let zeros = vec![
            vintage("2027-02-10T12:00:00Z", "z1", 0.0, false),
            vintage("2027-02-11T12:00:00Z", "z2", -0.0, false),
        ];
        assert!(matches!(
            revision_marker(&zeros, &series, day, at("2027-04-01T00:00:00Z")),
            RevisionMarker::Revised { revisions: 1, .. }
        ));
        // Input order does not matter and the input is never mutated.
        let mut reversed = obs.clone();
        reversed.reverse();
        assert_eq!(
            revision_marker(&reversed, &series, day, at("2027-04-01T00:00:00Z")),
            revision_marker(&obs, &series, day, at("2027-04-01T00:00:00Z"))
        );
        assert_eq!(obs, before);
    }
}
