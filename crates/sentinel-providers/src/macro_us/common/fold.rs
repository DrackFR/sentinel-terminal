//! Bitemporal vintage fold and `MacroObservation` conversion (SPEC-0034 §4.4.2–§4.4.5).
//!
//! Reuses SPEC-0028's [`VintageSegment`], [`SegmentDelta`], [`KnownAtBasis`] and
//! [`values_equal`] (`VALUE_REL_TOL`), while implementing the richer US federal rules:
//! Rule F (frozen publication), Rule L (latest confirmed release guarded by `pending`),
//! Rule C (capture with same-instant guard), and multi-publication MTS backfills.

use std::collections::HashMap;
use std::fmt::Write as _;

use jiff::civil::Date;
use jiff::Timestamp;
use sentinel_core::{MacroObservation, ProviderId, SeriesId, VintageId};

use super::attribution::{lookup_rule_l, EvidenceCtx, KnownAtEvidence, RevisionClass};
use super::capture::{UsCapture, UsRow};
use super::meta::UsDiagnostics;
use crate::error::ProviderError;
use crate::official::clock::capture_vintage;
use crate::vintage::{values_equal, SegmentDelta, VintageSegment};

fn same_row_value(a: Option<f64>, b: Option<f64>) -> bool {
    match (a, b) {
        (None, None) => true,
        (Some(x), Some(y)) => values_equal(x, y),
        _ => false,
    }
}

/// Pure, deterministic bitemporal fold (§4.4.2–§4.4.5).
///
/// Output is grouped by `observation_date` ascending; within one date, deltas are in
/// emission order (§4.4.5 group order), and each `Close` comes immediately before the
/// `New` that replaces it.
pub fn fold_us_capture(
    open: &[VintageSegment],
    capture: &UsCapture,
    ctx: &EvidenceCtx<'_>,
    diagnostics: &mut UsDiagnostics,
) -> Result<Vec<SegmentDelta>, ProviderError> {
    let captured_at = capture.captured_at;

    // Fast path: if `open` is strictly ascending by observation_date and all open, use a
    // zero-allocation cursor instead of building a HashMap (keeps 100k fold well under 40 ms).
    let open_strictly_sorted = open.iter().all(|s| s.realtime_end.is_none())
        && open
            .windows(2)
            .all(|w| w[0].observation_date < w[1].observation_date);
    let base_open: HashMap<Date, &VintageSegment> = if open_strictly_sorted {
        HashMap::new()
    } else {
        let mut map: HashMap<Date, &VintageSegment> = HashMap::with_capacity(open.len());
        for seg in open.iter().filter(|s| s.realtime_end.is_none()) {
            map.entry(seg.observation_date)
                .and_modify(|cur| {
                    if seg.first_seen > cur.first_seen {
                        *cur = seg;
                    }
                })
                .or_insert(seg);
        }
        map
    };
    let mut open_cursor: usize = 0;

    // For FrozenPerPublication: precompute R_k = max{e.released_at <= C} per reference date.
    let mut ref_release: HashMap<Date, Timestamp> = HashMap::new();
    if ctx.class == RevisionClass::FrozenPerPublication {
        for ev in ctx.releases {
            if ev.released_at > captured_at {
                continue;
            }
            if let Some(reference) = ev.reference {
                ref_release
                    .entry(reference)
                    .and_modify(|cur| {
                        if ev.released_at > *cur {
                            *cur = ev.released_at;
                        }
                    })
                    .or_insert(ev.released_at);
            }
        }
    }

    // Precompute Rule L candidate instant once (O(log n)); per-row check is O(1).
    let rule_l_r_star = lookup_rule_l(ctx.releases, ctx.pending, ctx.max_gap, captured_at, None);

    // Precompute vintage tag strings once.
    let tag_f = format!(
        "{}{}",
        ctx.provider_id,
        KnownAtEvidence::CalendarReference.tag_suffix()
    );
    let tag_l = format!(
        "{}{}",
        ctx.provider_id,
        KnownAtEvidence::CalendarLatest.tag_suffix()
    );
    let tag_c = format!(
        "{}{}",
        ctx.provider_id,
        KnownAtEvidence::Capture.tag_suffix()
    );

    // Avoid allocating/sorting an index array when rows are already ordered by (date, pub_key).
    let rows_sorted = capture
        .rows
        .windows(2)
        .all(|w| (w[0].observation_date, w[0].pub_key) <= (w[1].observation_date, w[1].pub_key));
    let sorted_indices: Vec<usize> = if rows_sorted {
        Vec::new()
    } else {
        let mut idx: Vec<usize> = (0..capture.rows.len()).collect();
        idx.sort_by(|&a, &b| {
            let ra = &capture.rows[a];
            let rb = &capture.rows[b];
            ra.observation_date
                .cmp(&rb.observation_date)
                .then_with(|| ra.pub_key.cmp(&rb.pub_key))
        });
        idx
    };

    let row_at = |i: usize| -> &UsRow {
        if rows_sorted {
            &capture.rows[i]
        } else {
            &capture.rows[sorted_indices[i]]
        }
    };

    let mut out = Vec::with_capacity(capture.rows.len());
    let mut canonical = String::with_capacity(128);
    let mut deduped: Vec<&UsRow> = Vec::with_capacity(4);
    let mut kept: Vec<&UsRow> = Vec::with_capacity(4);
    let series_str = capture.series_id.as_str();
    let total_rows = capture.rows.len();

    let mut pos = 0;
    while pos < total_rows {
        let date = row_at(pos).observation_date;
        let group_start = pos;
        while pos < total_rows && row_at(pos).observation_date == date {
            pos += 1;
        }

        // Step 1 (§4.4.5): collapse identical duplicates on (observation_date, pub_key);
        // differing values or flags are a Parse error.
        deduped.clear();
        for i in group_start..pos {
            let row = row_at(i);
            if let Some(prev) = deduped.last() {
                if prev.pub_key == row.pub_key {
                    if same_row_value(prev.value, row.value)
                        && prev.is_preliminary == row.is_preliminary
                    {
                        diagnostics.duplicates_collapsed =
                            diagnostics.duplicates_collapsed.saturating_add(1);
                        continue;
                    }
                    return Err(ProviderError::parse(
                        ctx.provider_id,
                        "conflicting duplicate rows for the same observation date and publication",
                    ));
                }
            }
            deduped.push(row);
        }

        // Step 2 (§4.4.5): multi-publication selection when FrozenPerPublication has pub_keys.
        kept.clear();
        if ctx.class == RevisionClass::FrozenPerPublication
            && deduped.len() > 1
            && deduped.iter().any(|r| r.pub_key.is_some())
        {
            let k_max = deduped.iter().filter_map(|r| r.pub_key).max();
            for &row in &deduped {
                let is_eligible = row.pub_key.is_some_and(|k| ref_release.contains_key(&k));
                let is_newest = row.pub_key.is_some() && row.pub_key == k_max;
                if is_eligible || is_newest {
                    kept.push(row);
                } else {
                    diagnostics.superseded_rows = diagnostics.superseded_rows.saturating_add(1);
                }
            }
        } else {
            kept.extend_from_slice(&deduped);
        }

        // Step 3: Fold each kept row in ascending pub_key order against current open segment P.
        let mut local_owned: Option<VintageSegment> = None;
        let initial_ref = if open_strictly_sorted {
            while open_cursor < open.len() && open[open_cursor].observation_date < date {
                open_cursor += 1;
            }
            open.get(open_cursor).filter(|s| s.observation_date == date)
        } else {
            base_open.get(&date).copied()
        };

        for &row in &kept {
            let current_open: Option<&VintageSegment> = local_owned.as_ref().or(initial_ref);

            // Rule 0: Out of order and missing.
            if let Some(seg) = current_open {
                if captured_at < seg.last_seen {
                    out.push(SegmentDelta::Ignored {
                        observation_date: date,
                    });
                    continue;
                }
            }
            let Some(value) = row.value else {
                continue;
            };

            // Rule 1: Same value and preliminary flag -> Extend.
            if let Some(seg) = current_open {
                if values_equal(seg.value, value) && seg.is_preliminary == row.is_preliminary {
                    out.push(SegmentDelta::Extend {
                        observation_date: date,
                        vintage_id: seg.vintage_id.clone(),
                        last_seen: captured_at,
                    });
                    if let Some(owned) = local_owned.as_mut() {
                        owned.last_seen = captured_at;
                    } else if let Some(base) = initial_ref {
                        let mut updated = base.clone();
                        updated.last_seen = captured_at;
                        local_owned = Some(updated);
                    }
                    continue;
                }
            }

            // Rule 2 (Rule F), Rule 4 (Rule L), Rule 5 (Rule C).
            let mut skip_rule_l = false;
            let mut chosen: Option<(Timestamp, KnownAtEvidence)> = None;

            if ctx.class == RevisionClass::FrozenPerPublication {
                if let Some(pub_key) = row.pub_key {
                    if let Some(&r_k) = ref_release.get(&pub_key) {
                        match current_open {
                            None => {
                                chosen = Some((r_k, KnownAtEvidence::CalendarReference));
                            }
                            Some(seg) if seg.known_at < r_k => {
                                chosen = Some((r_k, KnownAtEvidence::CalendarReference));
                            }
                            Some(seg) if r_k < seg.known_at => {
                                // Rule F(b): older publication -> skip silently.
                                continue;
                            }
                            Some(_) => {
                                // Rule F(c): conflict at same R_k -> warn and go straight to Rule C.
                                diagnostics.frozen_violations =
                                    diagnostics.frozen_violations.saturating_add(1);
                                tracing::warn!(
                                    provider = ctx.provider_id,
                                    series_id = %capture.series_id,
                                    "frozen publication conflict; falling back to capture timestamp"
                                );
                                skip_rule_l = true;
                            }
                        }
                    }
                }
            }

            if chosen.is_none() && !skip_rule_l {
                if let Some(r_star) = rule_l_r_star {
                    if current_open.is_none_or(|seg| seg.last_seen < r_star) {
                        chosen = Some((r_star, KnownAtEvidence::CalendarLatest));
                    }
                }
            }

            let (known_at, evidence) = match chosen {
                Some(pair) => pair,
                None => {
                    // Rule C with same-instant guard (§4.4.2).
                    if current_open.is_some_and(|seg| captured_at <= seg.known_at) {
                        diagnostics.same_instant_conflicts =
                            diagnostics.same_instant_conflicts.saturating_add(1);
                        continue;
                    }
                    (captured_at, KnownAtEvidence::Capture)
                }
            };

            let tag = match evidence {
                KnownAtEvidence::CalendarReference => tag_f.as_str(),
                KnownAtEvidence::CalendarLatest => tag_l.as_str(),
                KnownAtEvidence::Capture => tag_c.as_str(),
            };

            canonical.clear();
            let _ = write!(
                canonical,
                "{series_str}|{}|{value}|{}|",
                row.period_label, row.is_preliminary
            );
            if let Some(pk) = row.pub_key {
                let _ = write!(canonical, "{pk}");
            }
            let vintage_id = capture_vintage(tag, known_at, &canonical)?;

            if let Some(seg) = current_open {
                out.push(SegmentDelta::Close {
                    observation_date: date,
                    vintage_id: seg.vintage_id.clone(),
                    realtime_end: known_at,
                });
            }

            *diagnostics.evidence.entry(evidence.diag_key()).or_insert(0) += 1;

            let new_seg = VintageSegment {
                series_id: series_str.to_owned(),
                observation_date: date,
                value,
                is_preliminary: row.is_preliminary,
                known_at,
                known_at_basis: evidence.basis(),
                first_seen: captured_at,
                last_seen: captured_at,
                realtime_end: None,
                vintage_id: vintage_id.as_str().to_owned(),
            };
            local_owned = Some(new_seg.clone());
            out.push(SegmentDelta::New(new_seg));
        }
    }

    Ok(out)
}

/// Recovers the attribution evidence of a `New` delta from its vintage-id tag (§4.4.4).
///
/// The text before the first `'-'` must end in `".f"`, `".l"` or `".c"`. Returns `None`
/// for `Extend`, `Close`, `Ignored`, and for any `New` without one of those three tags.
#[must_use]
pub fn evidence_of(delta: &SegmentDelta) -> Option<KnownAtEvidence> {
    let SegmentDelta::New(seg) = delta else {
        return None;
    };
    let (tag, _) = seg.vintage_id.split_once('-')?;
    if tag.ends_with(".f") {
        Some(KnownAtEvidence::CalendarReference)
    } else if tag.ends_with(".l") {
        Some(KnownAtEvidence::CalendarLatest)
    } else if tag.ends_with(".c") {
        Some(KnownAtEvidence::Capture)
    } else {
        None
    }
}

/// Converts folded deltas into canonical [`MacroObservation`]s (§4.4.4).
///
/// Each `New` receives `realtime_end = Some(end)` when a `Close` delta in the same slice
/// shares its `(observation_date, vintage_id)`, and `None` otherwise.
pub fn observations_from_deltas(
    deltas: &[SegmentDelta],
    provider: &ProviderId,
) -> Result<Vec<MacroObservation>, ProviderError> {
    let mut closes: HashMap<(Date, &str), Timestamp> = HashMap::new();
    for delta in deltas {
        if let SegmentDelta::Close {
            observation_date,
            vintage_id,
            realtime_end,
        } = delta
        {
            closes.insert((*observation_date, vintage_id.as_str()), *realtime_end);
        }
    }

    let mut out = Vec::with_capacity(deltas.len());
    for delta in deltas {
        if let SegmentDelta::New(seg) = delta {
            let realtime_end = closes
                .get(&(seg.observation_date, seg.vintage_id.as_str()))
                .copied();
            out.push(MacroObservation {
                series_id: SeriesId::new(&seg.series_id)?,
                observation_date: seg.observation_date,
                known_at: seg.known_at,
                realtime_end,
                vintage_id: VintageId::new(&seg.vintage_id)?,
                value: seg.value,
                is_preliminary: seg.is_preliminary,
                source_provider: provider.clone(),
                snapshot_sha256: None,
            });
        }
    }
    Ok(out)
}
