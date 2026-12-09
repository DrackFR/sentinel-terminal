//! Folds one capture of a series against its **stored heads** (brief §2 "Fold", §3 D3
//! problem 2). Pure.
//!
//! Capture-basis sources (SGS, Focus, IBGE outside the release window) stamp every row
//! with the capture instant, so writing `parse_payload` output as is would turn every
//! re-capture into a fake vintage. Instead each stored head (the latest vintage of a
//! `(series, observation_date)`) becomes an open segment with `last_seen = known_at`, and
//! `sentinel_providers::vintage::fold_capture` decides per row:
//!
//! - same value and same `is_preliminary` → `Extend`: nothing is written;
//! - otherwise `New`: one appended row with `realtime_end = None`. `Close` deltas are
//!   dropped (append-only): the closure is implicit in the readers' latest-row selection.
//!
//! A new row's `vintage_id` is `<prefix>-off-<known_at>-<sha256>` when `known_at` is the
//! official release instant (basis `Official`, IBGE within 35 days) and
//! `<prefix>-cap-<known_at>-<sha256>` when it is the capture instant (basis `Fetch`), so
//! the UI can show the basis without a schema change (brief §7.5).

use std::collections::{BTreeMap, HashMap};

use jiff::civil::Date;
use jiff::Timestamp;
use sentinel_core::shp1::{PRODUCER_PARSE, PRODUCER_STAMP};
use sentinel_core::{MacroObservation, ProviderId, SeriesId, VintageId};
use sentinel_providers::official::clock::capture_vintage_string;
use sentinel_providers::vintage::{
    fold_capture, values_equal, Capture, KnownAtBasis, SegmentDelta,
};
use sentinel_providers::VintageSegment;
use sentinel_storage::MacroHead;

/// The `vintage_id` infix of a basis: `off` (official release instant) or `cap`
/// (capture instant).
#[must_use]
pub(crate) const fn basis_infix(basis: KnownAtBasis) -> &'static str {
    match basis {
        KnownAtBasis::Official => "off",
        KnownAtBasis::Fetch => "cap",
    }
}

/// `<prefix>-<off|cap>-<known_at YYYYMMDDTHHMMSSZ>-<sha256(date|value|p|f)>`.
///
/// # Errors
/// `PRODUCER_PARSE` when the id is not a valid `VintageId` (too long).
pub(crate) fn vintage_id(
    prefix: &str,
    basis: KnownAtBasis,
    known_at: Timestamp,
    observation_date: Date,
    value: f64,
    is_preliminary: bool,
) -> Result<VintageId, &'static str> {
    let flag = if is_preliminary { "p" } else { "f" };
    VintageId::new(capture_vintage_string(
        &format!("{prefix}-{}", basis_infix(basis)),
        known_at,
        &format!("{observation_date}|{value}|{flag}"),
    ))
    .map_err(|_| PRODUCER_PARSE)
}

/// The open segments of `heads` (one series): `first_seen = last_seen = known_at`.
fn open_segments(heads: &[&MacroHead]) -> Vec<VintageSegment> {
    heads
        .iter()
        .map(|h| VintageSegment {
            series_id: h.series_id.as_str().to_owned(),
            observation_date: h.observation_date,
            value: h.value,
            is_preliminary: h.is_preliminary,
            known_at: h.known_at,
            // Only "has an earlier segment" matters to the fold; the stored basis is in
            // the vintage id.
            known_at_basis: KnownAtBasis::Fetch,
            first_seen: h.known_at,
            last_seen: h.known_at,
            realtime_end: None,
            vintage_id: h.vintage_id.as_str().to_owned(),
        })
        .collect()
}

/// One capture of one series, ready to fold.
pub(crate) struct SeriesCapture<'a> {
    pub(crate) series_id: &'a SeriesId,
    /// The vintage prefix (`bcb-sgs-432`, `ibge-1737-63`, `bcb-focus-anuais-IPCA-2027`).
    pub(crate) prefix: &'a str,
    pub(crate) source_provider: &'a ProviderId,
    pub(crate) captured_at: Timestamp,
    /// `(observation_date, value, is_preliminary)` as parsed.
    pub(crate) rows: Vec<(Date, Option<f64>, bool)>,
    /// The official release instant of a date (IBGE calendar), or `None`.
    pub(crate) official: &'a dyn Fn(Date) -> Option<Timestamp>,
}

/// The rows to append for `capture` given the stored `heads` of its series: only the
/// fold's `New` deltas, each with `realtime_end = None` and a basis-tagged vintage id.
///
/// # Errors
/// `PRODUCER_STAMP` when a row would be known after its capture (Rule D3), or
/// `PRODUCER_PARSE` for an invalid vintage id.
pub(crate) fn new_rows(
    heads: &[&MacroHead],
    capture: &SeriesCapture<'_>,
) -> Result<Vec<MacroObservation>, &'static str> {
    let open = open_segments(heads);
    let deltas = fold_capture(
        &open,
        &Capture {
            series_id: capture.series_id.as_str(),
            vintage_prefix: capture.prefix,
            captured_at: capture.captured_at,
            rows: &capture.rows,
            official_known_at: capture.official,
        },
    );
    let mut out = Vec::new();
    for delta in deltas {
        let SegmentDelta::New(seg) = delta else {
            continue;
        };
        out.push(MacroObservation {
            series_id: capture.series_id.clone(),
            observation_date: seg.observation_date,
            known_at: seg.known_at,
            realtime_end: None,
            vintage_id: vintage_id(
                capture.prefix,
                seg.known_at_basis,
                seg.known_at,
                seg.observation_date,
                seg.value,
                seg.is_preliminary,
            )?,
            value: seg.value,
            is_preliminary: seg.is_preliminary,
            source_provider: capture.source_provider.clone(),
            snapshot_sha256: None,
        });
    }
    check_stamps(&out, capture.captured_at)?;
    Ok(out)
}

/// Folds ALFRED vintage observations (official `known_at` from `realtime_start`, possibly
/// multiple historical vintages per `observation_date`) against the stored heads of one
/// series.
///
/// - Every emitted row carries `realtime_end = None` (append-only; closure is implicit in
///   the readers' `QUALIFY`) and a `-off-` vintage id (`KnownAtBasis::Official`).
/// - An incremental ALFRED window clips unchanged observations to the request's
///   `realtime_start` (brief §3 problem 3): equal value and `is_preliminary` against the
///   current head is dropped (0 rows written).
/// - A real revision appends a new row with its own ALFRED `known_at`, never overwriting
///   earlier vintages.
///
/// # Errors
/// `PRODUCER_STAMP` when any row has `known_at > captured_at` (Rule D3), or
/// `PRODUCER_PARSE` for an invalid vintage id.
pub(crate) fn new_alfred_rows(
    heads: &[&MacroHead],
    incoming: &[MacroObservation],
    prefix: &str,
    captured_at: Timestamp,
) -> Result<Vec<MacroObservation>, &'static str> {
    let mut current: HashMap<Date, (Timestamp, f64, bool)> = HashMap::with_capacity(heads.len());
    for head in heads {
        current
            .entry(head.observation_date)
            .and_modify(|cur| {
                if head.known_at > cur.0 {
                    *cur = (head.known_at, head.value, head.is_preliminary);
                }
            })
            .or_insert((head.known_at, head.value, head.is_preliminary));
    }
    let mut ordered: Vec<&MacroObservation> = incoming.iter().collect();
    ordered.sort_by(|a, b| {
        (a.observation_date, a.known_at, a.vintage_id.as_str()).cmp(&(
            b.observation_date,
            b.known_at,
            b.vintage_id.as_str(),
        ))
    });
    let mut out = Vec::new();
    for row in ordered {
        if row.known_at > captured_at {
            return Err(PRODUCER_STAMP);
        }
        if let Some(&(cur_known, cur_val, cur_prelim)) = current.get(&row.observation_date) {
            if row.known_at < cur_known {
                continue;
            }
            if values_equal(cur_val, row.value) && cur_prelim == row.is_preliminary {
                continue;
            }
        }
        out.push(MacroObservation {
            series_id: row.series_id.clone(),
            observation_date: row.observation_date,
            known_at: row.known_at,
            realtime_end: None,
            vintage_id: vintage_id(
                prefix,
                KnownAtBasis::Official,
                row.known_at,
                row.observation_date,
                row.value,
                row.is_preliminary,
            )?,
            value: row.value,
            is_preliminary: row.is_preliminary,
            source_provider: row.source_provider.clone(),
            snapshot_sha256: None,
        });
        current.insert(
            row.observation_date,
            (row.known_at, row.value, row.is_preliminary),
        );
    }
    check_stamps(&out, captured_at)?;
    Ok(out)
}

/// Rule D3: every row has `known_at <= captured_at`.
///
/// # Errors
/// `PRODUCER_STAMP` when a row is known after its capture.
pub(crate) fn check_stamps(
    rows: &[MacroObservation],
    captured_at: Timestamp,
) -> Result<(), &'static str> {
    if rows.iter().any(|r| r.known_at > captured_at) {
        return Err(PRODUCER_STAMP);
    }
    Ok(())
}

/// Groups rows by observation year **across series**: one `write_macro_vintages` call
/// (one file) per year per job.
#[must_use]
pub(crate) fn by_year(rows: Vec<MacroObservation>) -> BTreeMap<i16, Vec<MacroObservation>> {
    let mut out: BTreeMap<i16, Vec<MacroObservation>> = BTreeMap::new();
    for row in rows {
        out.entry(row.observation_date.year())
            .or_default()
            .push(row);
    }
    out
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]
    use super::*;
    use jiff::civil::date;

    fn at(s: &str) -> Timestamp {
        s.parse().unwrap()
    }

    fn head(day: Date, value: f64, prelim: bool, known: &str) -> MacroHead {
        MacroHead {
            series_id: SeriesId::new("bcb.sgs.189").unwrap(),
            observation_date: day,
            value,
            is_preliminary: prelim,
            known_at: at(known),
            vintage_id: VintageId::new("bcb-sgs-189-cap-x").unwrap(),
        }
    }

    fn fold(
        heads: &[MacroHead],
        rows: Vec<(Date, Option<f64>, bool)>,
        captured: &str,
    ) -> Vec<MacroObservation> {
        let sid = SeriesId::new("bcb.sgs.189").unwrap();
        let pid = ProviderId::new("bcb").unwrap();
        let heads: Vec<&MacroHead> = heads.iter().collect();
        new_rows(
            &heads,
            &SeriesCapture {
                series_id: &sid,
                prefix: "bcb-sgs-189",
                source_provider: &pid,
                captured_at: at(captured),
                rows,
                official: &|_| None,
            },
        )
        .unwrap()
    }

    #[test]
    fn unchanged_recapture_folds_to_nothing_and_changes_fold_to_one_row() {
        let heads = [
            head(date(2026, 9, 1), 0.4, false, "2026-10-01T12:00:00Z"),
            head(date(2026, 10, 1), 0.2, true, "2026-10-01T12:00:00Z"),
        ];
        let same = vec![
            (date(2026, 9, 1), Some(0.4), false),
            (date(2026, 10, 1), Some(0.2), true),
        ];
        assert!(fold(&heads, same, "2026-11-01T12:00:00Z").is_empty());
        let changed = vec![
            (date(2026, 9, 1), Some(0.5), false),
            (date(2026, 10, 1), Some(0.2), true),
        ];
        let rows = fold(&heads, changed, "2026-11-01T12:00:00Z");
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].value, 0.5);
        assert_eq!(rows[0].realtime_end, None);
        assert!(rows[0]
            .vintage_id
            .as_str()
            .starts_with("bcb-sgs-189-cap-20261101T120000Z-"));
        // Preliminary → final with the same value is a new vintage.
        let finalised = vec![(date(2026, 10, 1), Some(0.2), false)];
        let rows = fold(&heads, finalised, "2026-11-01T12:00:00Z");
        assert_eq!(rows.len(), 1);
        assert!(!rows[0].is_preliminary);
    }

    /// Brief PR2 test: a row known after its capture is `PRODUCER_STAMP`.
    #[test]
    fn a_row_known_after_its_capture_is_refused() {
        let mut rows = fold(
            &[],
            vec![(date(2026, 9, 1), Some(0.4), false)],
            "2026-11-01T12:00:00Z",
        );
        assert_eq!(check_stamps(&rows, at("2026-11-01T12:00:00Z")), Ok(()));
        rows[0].known_at = at("2026-11-01T12:00:00.000000001Z");
        assert_eq!(
            check_stamps(&rows, at("2026-11-01T12:00:00Z")),
            Err(PRODUCER_STAMP)
        );
    }

    #[test]
    fn rows_group_by_observation_year_across_series() {
        let mut rows = fold(
            &[],
            vec![
                (date(2025, 12, 1), Some(1.0), false),
                (date(2026, 1, 1), Some(2.0), false),
            ],
            "2026-11-01T12:00:00Z",
        );
        let mut other = rows[1].clone();
        other.series_id = SeriesId::new("bcb.sgs.432").unwrap();
        rows.push(other);
        let groups = by_year(rows);
        assert_eq!(groups.keys().copied().collect::<Vec<_>>(), [2025, 2026]);
        assert_eq!(groups[&2026].len(), 2);
    }

    fn alfred_obs(day: Date, value: f64, known: &str, vid: &str) -> MacroObservation {
        MacroObservation {
            series_id: SeriesId::new("fred.CPIAUCSL").unwrap(),
            observation_date: day,
            known_at: at(known),
            realtime_end: None,
            vintage_id: VintageId::new(vid).unwrap(),
            value,
            is_preliminary: false,
            source_provider: ProviderId::new("fred_alfred").unwrap(),
            snapshot_sha256: None,
        }
    }

    /// Brief PR4 tests: historical revisions all persist with `-off-`; an incremental
    /// clipped vintage with the same value writes 0 rows; a real revision writes 1 row;
    /// a row known after capture is refused (`PRODUCER_STAMP`).
    #[test]
    fn alfred_fold_drops_clipped_duplicates_and_keeps_revisions() {
        let initial = [
            alfred_obs(
                date(2026, 9, 1),
                320.0,
                "2026-10-16T05:00:00Z",
                "alfred-CPIAUCSL-20261015",
            ),
            alfred_obs(
                date(2026, 9, 1),
                320.5,
                "2026-11-14T06:00:00Z",
                "alfred-CPIAUCSL-20261113",
            ),
        ];
        let first =
            new_alfred_rows(&[], &initial, "fred-CPIAUCSL", at("2026-12-09T12:00:00Z")).unwrap();
        assert_eq!(first.len(), 2);
        assert!(first
            .iter()
            .all(|r| r.realtime_end.is_none() && r.vintage_id.as_str().contains("-off-")));

        let stored = MacroHead {
            series_id: first[1].series_id.clone(),
            observation_date: first[1].observation_date,
            value: first[1].value,
            is_preliminary: false,
            known_at: first[1].known_at,
            vintage_id: first[1].vintage_id.clone(),
        };
        // Incremental ALFRED window clipped realtime_start to a later date, same value -> 0 rows.
        let clipped = [alfred_obs(
            date(2026, 9, 1),
            320.5,
            "2026-12-02T06:00:00Z",
            "alfred-CPIAUCSL-20261201",
        )];
        assert!(new_alfred_rows(
            &[&stored],
            &clipped,
            "fred-CPIAUCSL",
            at("2026-12-09T12:00:00Z"),
        )
        .unwrap()
        .is_empty());

        // Real revision -> 1 row.
        let revised = [alfred_obs(
            date(2026, 9, 1),
            320.8,
            "2026-12-11T06:00:00Z",
            "alfred-CPIAUCSL-20261210",
        )];
        let rows = new_alfred_rows(
            &[&stored],
            &revised,
            "fred-CPIAUCSL",
            at("2026-12-11T12:00:00Z"),
        )
        .unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].value, 320.8);
        assert_eq!(rows[0].known_at, at("2026-12-11T06:00:00Z"));
        assert!(rows[0].vintage_id.as_str().contains("-off-"));

        // Known after capture -> PRODUCER_STAMP.
        assert_eq!(
            new_alfred_rows(
                &[&stored],
                &revised,
                "fred-CPIAUCSL",
                at("2026-12-10T12:00:00Z"),
            ),
            Err(PRODUCER_STAMP)
        );
    }
}
