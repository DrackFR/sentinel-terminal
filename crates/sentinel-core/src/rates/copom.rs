//! Copom-implied Selic path (`WIRP.BR`) and the Focus survey premium (`WIRP PREM`),
//! SPEC-0030 §4.6. Pure: no I/O, no clock; `f64` arithmetic (the decimal backend of the
//! spec body was cut by the 2026-12-10 amendment).
//!
//! Model (hypotheses [`HYPOTHESES`], echoed by every consumer):
//! * The DI1 rate to a maturity is the business-day-weighted geometric average of the
//!   overnight DI (CDI) to that maturity (H1), on the ANBIMA 252 calendar (H6, H8).
//! * The CDI sits a constant spread `s` (bp) off the Selic target (H2); `s` is the median
//!   of `CDI(SGS 4389) − target(SGS 432)` over the last business days before the session
//!   ([`spread_bp`]). There is no default spread: without enough pairs the path is not
//!   computed.
//! * The CDI only changes on the effective date of a scheduled Copom meeting, the
//!   business day after the decision (H3, Res. BCB 61/2021 art. 1º § 2º), and is flat
//!   in between (H4).
//!
//! [`implied_path`] bootstraps one CDI level per meeting regime from consecutive
//! flat-forward vertices with the deterministic pass solver of §4.6.5, and reports a
//! typed reason for every meeting it cannot price. [`two_point`] maps a move onto the
//! 25 / 50 bp step grid (H7, a display convention), and [`prem_bp`] is the survey
//! premium of §4.6.9.

use jiff::civil::Date;

use crate::calendar::{Anbima, CalendarError};

/// Hypotheses of every `WIRP.BR` result: `(id, text)`.
pub const HYPOTHESES: [(&str, &str); 8] = [
    (
        "H1",
        "Expectations hypothesis: no term premium in DI1 rates",
    ),
    (
        "H2",
        "Constant CDI − Selic target spread (median of SGS 4389 − SGS 432)",
    ),
    (
        "H3",
        "Moves only on the effective dates of scheduled Copom meetings",
    ),
    ("H4", "CDI flat between meetings"),
    ("H5", "All vertices from one DI1 session"),
    ("H6", "Business days from the ANBIMA calendar"),
    (
        "H7",
        "Step probabilities are a two-point display convention",
    ),
    ("H8", "252-business-day exponential compounding"),
];
/// The extra hypothesis of `WIRP PREM`.
pub const PREM_HYPOTHESIS: (&str, &str) = (
    "H9",
    "The Focus median is a point expectation, not a market price",
);
/// Step grids of the probability convention, bp (H7).
pub const STEP_GRIDS_BP: [f64; 2] = [25.0, 50.0];
/// A move beyond this many bp gets no probabilities and is flagged implausible.
pub const MAX_MOVE_BP: f64 = 300.0;
/// Business days before the session searched for spread pairs.
pub const SPREAD_WINDOW_DU: i32 = 10;
/// Most recent pairs kept for the spread median.
pub const SPREAD_MAX_PAIRS: usize = 5;
/// Fewer kept pairs than this: no spread.
pub const SPREAD_MIN_PAIRS: usize = 3;
/// A Focus median older than this many calendar days at the session is stale.
pub const SURVEY_MAX_AGE_DAYS: i64 = 8;

/// Effective date of a Copom decision: the next ANBIMA business day after it.
///
/// # Errors
/// [`CalendarError`] outside the calendar.
pub fn effective_date(decision: Date) -> Result<Date, CalendarError> {
    Anbima::add_business_days(decision, 1)
}

/// The DI1 session a capture belongs to: `local` (São Paulo civil date) when it is an
/// ANBIMA business day and the capture is at or after 09:00 local, else the previous
/// business day (before the open the quotes are the previous session's).
///
/// # Errors
/// [`CalendarError`] outside the calendar.
pub fn session_of(local: Date, hour: i8) -> Result<Date, CalendarError> {
    if hour >= 9 && Anbima::is_business_day(local)? {
        Ok(local)
    } else {
        Anbima::add_business_days(local, -1)
    }
}

/// Spread estimate (H2).
#[derive(Debug, Clone, PartialEq)]
pub struct Spread {
    /// `s` in bp (usually negative).
    pub bp: f64,
    /// Dates used, newest first.
    pub dates: Vec<Date>,
}

/// Why no spread (§4.6.5).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SpreadError {
    /// Fewer than [`SPREAD_MIN_PAIRS`] dates have both series.
    InsufficientPairs { found: usize },
    /// The session is outside the calendar.
    Calendar(CalendarError),
}

/// `s` = median of `(CDI − target) × 100` bp over the up to [`SPREAD_MAX_PAIRS`] most
/// recent business days strictly before `d0`, within [`SPREAD_WINDOW_DU`] business days,
/// with a CDI value (`(date, % a.a.)`) and a target in force (the latest `target` value
/// on or before that date). An even count takes the mean of the two middle values.
///
/// # Errors
/// [`SpreadError`].
pub fn spread_bp(
    d0: Date,
    cdi: &[(Date, f64)],
    target: &[(Date, f64)],
) -> Result<Spread, SpreadError> {
    let start = Anbima::add_business_days(d0, -SPREAD_WINDOW_DU).map_err(SpreadError::Calendar)?;
    let mut pairs: Vec<(Date, f64)> = cdi
        .iter()
        .filter(|(d, v)| *d >= start && *d < d0 && v.is_finite())
        .filter(|(d, _)| Anbima::is_business_day(*d).unwrap_or(false))
        .filter_map(|(d, c)| {
            // The target is a step function: the latest value on or before `d`.
            let t = target
                .iter()
                .filter(|(td, tv)| td <= d && tv.is_finite())
                .max_by_key(|(td, _)| *td)?;
            Some((*d, (c - t.1) * 100.0))
        })
        .collect();
    pairs.sort_by_key(|p| std::cmp::Reverse(p.0));
    pairs.dedup_by(|later, earlier| later.0 == earlier.0);
    pairs.truncate(SPREAD_MAX_PAIRS);
    if pairs.len() < SPREAD_MIN_PAIRS {
        return Err(SpreadError::InsufficientPairs { found: pairs.len() });
    }
    let mut v: Vec<f64> = pairs.iter().map(|p| p.1).collect();
    v.sort_by(f64::total_cmp);
    let n = v.len();
    let bp = if n % 2 == 1 {
        v[n / 2]
    } else {
        (v[n / 2 - 1] + v[n / 2]) / 2.0
    };
    Ok(Spread {
        bp,
        dates: pairs.into_iter().map(|p| p.0).collect(),
    })
}

/// One curve vertex: business days from the session and the DI1 rate, % a.a. (252).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Vertex {
    pub du: i32,
    pub rate: f64,
}

/// Inputs of [`implied_path`].
#[derive(Debug, Clone, PartialEq)]
pub struct PathInput {
    /// DI1 vertices of one session (any order).
    pub vertices: Vec<Vertex>,
    /// Effective business days `e_k ≥ 1` of the meetings, in meeting order.
    pub meetings: Vec<i32>,
    /// Selic target in force on the session, % a.a.
    pub target_0: f64,
    /// `s`, bp.
    pub spread_bp: f64,
    /// Business days to the end of the published schedule: vertices beyond it are
    /// excluded (an unpublished meeting could fall before them).
    pub horizon_du: Option<i32>,
}

/// Why a meeting has no implied level (§4.6.6).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MeetingReason {
    /// The meeting takes effect at or after the last usable vertex.
    NoVertexAfterMeeting,
    /// Two meetings take effect on one day; the earlier one carries no regime.
    ZeroDuRegime,
    /// Still two unknowns in every interval covering it.
    MultipleMeetingsBetweenVertices,
    /// A non-finite intermediate or a level at or below −100 %.
    NumericFailure,
}

impl MeetingReason {
    /// Upper-snake code for the wire.
    #[must_use]
    pub const fn code(self) -> &'static str {
        match self {
            Self::NoVertexAfterMeeting => "NO_VERTEX_AFTER_MEETING",
            Self::ZeroDuRegime => "ZERO_DU_REGIME",
            Self::MultipleMeetingsBetweenVertices => "MULTIPLE_MEETINGS_BETWEEN_VERTICES",
            Self::NumericFailure => "NUMERIC_FAILURE",
        }
    }
}

/// Two-point step probabilities (H7).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TwoPoint {
    pub grid_bp: f64,
    /// Lower grid point, bp (`hi = lo + grid`).
    pub lo_bp: f64,
    pub hi_bp: f64,
    /// Rounded half-up to 4 decimals each.
    pub p_lo: f64,
    pub p_hi: f64,
}

/// A solved meeting.
#[derive(Debug, Clone, PartialEq)]
pub struct Solved {
    /// Implied CDI of the regime, % a.a.
    pub cdi: f64,
    /// Implied Selic target after the meeting: `cdi − s/100`, % a.a.
    pub target: f64,
    /// `(target_k − target_{k−1}) × 100`; `None` when the previous target is unknown.
    pub move_bp: Option<f64>,
    /// The interval `(a, b)` (business days) it was solved from.
    pub solved_from: (i32, i32),
    /// `|move| > MAX_MOVE_BP`: no probabilities.
    pub implausible: bool,
    /// One entry per [`STEP_GRIDS_BP`] grid (empty without a plausible move).
    pub steps: Vec<TwoPoint>,
}

/// One meeting of the path, in input order.
#[derive(Debug, Clone, PartialEq)]
pub struct MeetingPricing {
    pub effective_du: i32,
    pub result: Result<Solved, MeetingReason>,
}

/// Interval consistency residual: observed minus model forward, bp (never fed back).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Residual {
    pub from_du: i32,
    pub to_du: i32,
    pub bp: f64,
}

/// A bootstrapped path.
#[derive(Debug, Clone, PartialEq)]
pub struct ImpliedPath {
    /// `target_0 + s/100`, % a.a.
    pub cdi_0: f64,
    pub meetings: Vec<MeetingPricing>,
    pub residuals: Vec<Residual>,
    /// Business days of the vertices left out as beyond the schedule horizon.
    pub excluded_du: Vec<i32>,
}

/// Why no path at all.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PathError {
    /// No vertex with `0 < du ≤ horizon`.
    NoVertexWithinHorizon,
    /// Two vertices on one business day with different rates.
    DuplicateVertex,
    /// A non-finite input, a rate at or below −100 %, or `e_k < 1`.
    InvalidInput,
}

impl PathError {
    /// Upper-snake code for the wire.
    #[must_use]
    pub const fn code(self) -> &'static str {
        match self {
            Self::NoVertexWithinHorizon => "NO_VERTEX_WITHIN_SCHEDULE_COVERAGE",
            Self::DuplicateVertex => "DUPLICATE_VERTEX",
            Self::InvalidInput => "INVALID_INPUT",
        }
    }
}

/// `x` rounded half-up to 4 decimals.
fn round4(x: f64) -> f64 {
    let y = x * 10_000.0;
    (y + (y.abs() * 4.0 * f64::EPSILON).copysign(y)).round() / 10_000.0
}

/// Two-point mapping of `delta_bp` on `grid_bp` (25 or 50): `lo = G·⌊Δ/G⌋`,
/// `P(hi) = (Δ − lo)/G`. `None` for another grid or a non-finite move.
#[must_use]
pub fn two_point(delta_bp: f64, grid_bp: f64) -> Option<TwoPoint> {
    if !delta_bp.is_finite() || !STEP_GRIDS_BP.contains(&grid_bp) {
        return None;
    }
    let q = delta_bp / grid_bp;
    // A move a rounding error off a grid point sits on it.
    let k = if (q - q.round()).abs() < 1e-9 {
        q.round()
    } else {
        q.floor()
    };
    let lo = grid_bp * k;
    let p_hi = ((delta_bp - lo) / grid_bp).clamp(0.0, 1.0);
    Some(TwoPoint {
        grid_bp,
        lo_bp: lo,
        hi_bp: lo + grid_bp,
        p_lo: round4(1.0 - p_hi),
        p_hi: round4(p_hi),
    })
}

/// `ln(1 + r/100)` of a rate in % a.a.
fn ln1p_pct(r: f64) -> f64 {
    (r / 100.0).ln_1p()
}

/// Regime state of the solver.
#[derive(Debug, Clone, Copy, PartialEq)]
enum State {
    /// `ln(1 + c/100)` and the interval it came from (`None` for regime 0).
    Known(f64, Option<(i32, i32)>),
    Unknown,
    Failed(MeetingReason),
}

/// Bootstraps the implied CDI per meeting regime (§4.6.5).
///
/// Regime 0 covers business days `[0, e_1)` at the known `cdi_0`; regime `k` covers
/// `[e_k, e_{k+1})`. Each pair of consecutive vertices `(a, b)` (with `(0, F = 1)` first)
/// gives `ln F_b − ln F_a = Σ_k du_k(a,b)/252 · ln(1 + c_k/100)`. Each pass solves, from
/// the knowns at its start, every regime that is the only unknown of some interval,
/// choosing the interval with the most business days in that regime (then the earliest).
///
/// # Errors
/// [`PathError`].
#[allow(clippy::too_many_lines)]
pub fn implied_path(input: &PathInput) -> Result<ImpliedPath, PathError> {
    let finite = input.target_0.is_finite()
        && input.spread_bp.is_finite()
        && input
            .vertices
            .iter()
            .all(|v| v.rate.is_finite() && v.rate > -100.0)
        && input.meetings.iter().all(|e| *e >= 1)
        && input.meetings.windows(2).all(|w| w[0] <= w[1]);
    if !finite {
        return Err(PathError::InvalidInput);
    }
    let mut vertices: Vec<Vertex> = input
        .vertices
        .iter()
        .copied()
        .filter(|v| v.du > 0)
        .collect();
    vertices.sort_by_key(|v| v.du);
    let mut deduped: Vec<Vertex> = Vec::with_capacity(vertices.len());
    for v in vertices {
        match deduped.last() {
            Some(last) if last.du == v.du => {
                if (last.rate - v.rate).abs() > 1e-12 {
                    return Err(PathError::DuplicateVertex);
                }
            }
            _ => deduped.push(v),
        }
    }
    let (used, excluded): (Vec<Vertex>, Vec<Vertex>) = deduped
        .into_iter()
        .partition(|v| input.horizon_du.is_none_or(|h| v.du <= h));
    let Some(v_last) = used.last().map(|v| v.du) else {
        return Err(PathError::NoVertexWithinHorizon);
    };
    let cdi_0 = input.target_0 + input.spread_bp / 100.0;
    if cdi_0 <= -100.0 {
        return Err(PathError::InvalidInput);
    }
    let k_count = input.meetings.len();
    // Regime bounds: regime 0 = [0, e_1), regime k = [e_k, e_{k+1}).
    let start = |k: usize| if k == 0 { 0 } else { input.meetings[k - 1] };
    let end = |k: usize| input.meetings.get(k).copied().unwrap_or(i32::MAX);
    let mut state: Vec<State> = Vec::with_capacity(k_count + 1);
    state.push(State::Known(ln1p_pct(cdi_0), None));
    for k in 1..=k_count {
        state.push(if start(k) == end(k) {
            State::Failed(MeetingReason::ZeroDuRegime)
        } else if start(k) >= v_last {
            State::Failed(MeetingReason::NoVertexAfterMeeting)
        } else {
            State::Unknown
        });
    }
    // Intervals: (a, b, ln F_b − ln F_a).
    let log_f = |v: &Vertex| f64::from(v.du) / 252.0 * ln1p_pct(v.rate);
    let mut intervals: Vec<(i32, i32, f64)> = Vec::with_capacity(used.len());
    let mut prev = (0, 0.0);
    for v in &used {
        let lf = log_f(v);
        intervals.push((prev.0, v.du, lf - prev.1));
        prev = (v.du, lf);
    }
    let overlap = |k: usize, a: i32, b: i32| (b.min(end(k)) - a.max(start(k))).max(0);
    let mut winners: Vec<usize> = Vec::new();
    loop {
        // Candidates fixed at the pass start: (regime, overlap, a, interval index).
        let mut best: Vec<Option<(i32, i32, usize)>> = vec![None; k_count + 1];
        for (idx, (a, b, _)) in intervals.iter().enumerate() {
            let mut unknown = None;
            let mut blocked = false;
            let mut count = 0;
            for (k, st) in state.iter().enumerate() {
                if overlap(k, *a, *b) == 0 {
                    continue;
                }
                match st {
                    State::Known(..) => {}
                    State::Unknown => {
                        count += 1;
                        unknown = Some(k);
                    }
                    State::Failed(_) => blocked = true,
                }
            }
            let (Some(u), 1, false) = (unknown, count, blocked) else {
                continue;
            };
            let du = overlap(u, *a, *b);
            let better = match best[u] {
                None => true,
                Some((bdu, ba, _)) => du > bdu || (du == bdu && *a < ba),
            };
            if better {
                best[u] = Some((du, *a, idx));
            }
        }
        let chosen: Vec<(usize, usize)> = best
            .iter()
            .enumerate()
            .filter_map(|(k, c)| c.map(|(_, _, idx)| (k, idx)))
            .collect();
        if chosen.is_empty() {
            break;
        }
        let snapshot = state.clone();
        for (u, idx) in chosen {
            let (a, b, growth) = intervals[idx];
            let known: f64 = snapshot
                .iter()
                .enumerate()
                .filter(|(k, _)| *k != u)
                .map(|(k, st)| match st {
                    State::Known(l, _) => f64::from(overlap(k, a, b)) / 252.0 * l,
                    _ => 0.0,
                })
                .sum();
            let du_u = f64::from(overlap(u, a, b));
            let l = (growth - known) * 252.0 / du_u;
            let c = l.exp_m1() * 100.0;
            state[u] = if l.is_finite() && c.is_finite() && c > -100.0 {
                State::Known(l, Some((a, b)))
            } else {
                State::Failed(MeetingReason::NumericFailure)
            };
            winners.push(idx);
        }
    }
    // Consistency residuals of the fully known intervals that solved nothing.
    let mut residuals = Vec::new();
    for (idx, (a, b, growth)) in intervals.iter().enumerate() {
        if winners.contains(&idx) || b <= a {
            continue;
        }
        let mut model = 0.0;
        let mut complete = true;
        for (k, st) in state.iter().enumerate() {
            let du = overlap(k, *a, *b);
            if du == 0 {
                continue;
            }
            match st {
                State::Known(l, _) => model += f64::from(du) / 252.0 * l,
                _ => complete = false,
            }
        }
        if complete {
            let span = 252.0 / f64::from(b - a);
            let r_obs = (growth * span).exp_m1() * 100.0;
            let r_model = (model * span).exp_m1() * 100.0;
            residuals.push(Residual {
                from_du: *a,
                to_du: *b,
                bp: (r_obs - r_model) * 100.0,
            });
        }
    }
    // Targets and moves, in meeting order.
    let s = input.spread_bp / 100.0;
    let mut prev_target = Some(input.target_0);
    let mut meetings = Vec::with_capacity(k_count);
    for (st, effective_du) in state.iter().skip(1).zip(&input.meetings) {
        let result = match *st {
            State::Known(l, from) => {
                let cdi = l.exp_m1() * 100.0;
                let target = cdi - s;
                let move_bp = prev_target.map(|p| (target - p) * 100.0);
                let implausible = move_bp.is_some_and(|m| m.abs() > MAX_MOVE_BP);
                let steps = match move_bp {
                    Some(m) if !implausible => STEP_GRIDS_BP
                        .iter()
                        .filter_map(|g| two_point(m, *g))
                        .collect(),
                    _ => Vec::new(),
                };
                Ok(Solved {
                    cdi,
                    target,
                    move_bp,
                    solved_from: from.unwrap_or((0, 0)),
                    implausible,
                    steps,
                })
            }
            State::Unknown => Err(MeetingReason::MultipleMeetingsBetweenVertices),
            State::Failed(r) => Err(r),
        };
        prev_target = result.as_ref().ok().map(|s| s.target);
        meetings.push(MeetingPricing {
            effective_du: *effective_du,
            result,
        });
    }
    Ok(ImpliedPath {
        cdi_0,
        meetings,
        residuals,
        excluded_du: excluded.iter().map(|v| v.du).collect(),
    })
}

/// Why no survey premium (§4.6.9).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PremReason {
    /// No Focus median for the meeting at the cutoff.
    SurveyUnavailable,
    /// The latest median is older than [`SURVEY_MAX_AGE_DAYS`] at the session.
    StaleSurvey,
    /// The meeting has no implied target.
    TargetIndeterminate,
}

impl PremReason {
    /// Upper-snake code for the wire.
    #[must_use]
    pub const fn code(self) -> &'static str {
        match self {
            Self::SurveyUnavailable => "SURVEY_UNAVAILABLE",
            Self::StaleSurvey => "STALE_SURVEY",
            Self::TargetIndeterminate => "TARGET_INDETERMINATE",
        }
    }
}

/// `PREM_k = (target_k(implied) − median_k) × 100` bp; `survey` is `(survey date, median)`
/// of the latest Focus row known at the cutoff, `d0` the curve's session. Positive: the
/// market prices more tightening than the survey.
///
/// # Errors
/// [`PremReason`].
pub fn prem_bp(
    implied: Option<f64>,
    survey: Option<(Date, f64)>,
    d0: Date,
) -> Result<f64, PremReason> {
    let (date, median) = survey
        .filter(|s| s.1.is_finite())
        .ok_or(PremReason::SurveyUnavailable)?;
    let age = date
        .until(d0)
        .ok()
        .map_or(i64::MAX, |span| i64::from(span.get_days()));
    if age > SURVEY_MAX_AGE_DAYS {
        return Err(PremReason::StaleSurvey);
    }
    let target = implied.ok_or(PremReason::TargetIndeterminate)?;
    Ok((target - median) * 100.0)
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::float_cmp)]
    use super::*;

    fn d(s: &str) -> Date {
        s.parse().unwrap()
    }

    fn close(a: f64, b: f64) {
        assert!((a - b).abs() < 1e-9, "{a} != {b}");
    }

    /// DI1 rate to `du` given regime levels `(from, to, cdi %)`.
    fn di_rate(du: i32, regimes: &[(i32, i32, f64)]) -> f64 {
        let log: f64 = regimes
            .iter()
            .map(|(a, b, c)| f64::from((du.min(*b) - a).max(0)) / 252.0 * (1.0 + c / 100.0).ln())
            .sum();
        ((log * 252.0 / f64::from(du)).exp() - 1.0) * 100.0
    }

    fn solved(p: &MeetingPricing) -> &Solved {
        p.result.as_ref().unwrap()
    }

    #[test]
    fn effective_dates_and_sessions_follow_anbima_business_days() {
        // Wednesday decision → Thursday; Friday decision → Monday.
        assert_eq!(effective_date(d("2026-12-09")).unwrap(), d("2026-12-10"));
        assert_eq!(effective_date(d("2027-01-29")).unwrap(), d("2027-02-01"));
        // Friday before a Monday holiday (2026-09-07, Independência) → Tuesday; a Saturday
        // decision → Monday.
        assert_eq!(effective_date(d("2026-09-04")).unwrap(), d("2026-09-08"));
        assert_eq!(effective_date(d("2026-12-12")).unwrap(), d("2026-12-14"));
        assert_eq!(session_of(d("2026-12-08"), 15).unwrap(), d("2026-12-08"));
        assert_eq!(session_of(d("2026-12-08"), 8).unwrap(), d("2026-12-07"));
        // Saturday → Friday.
        assert_eq!(session_of(d("2026-12-12"), 15).unwrap(), d("2026-12-11"));
    }

    #[test]
    fn spread_is_the_median_of_the_most_recent_pairs_before_the_session() {
        let d0 = d("2026-12-08");
        // Target 14.25 since November (a step function: one row covers every later date).
        let target = vec![(d("2026-11-05"), 14.25)];
        // Diffs (bp): 12-01 −50, 12-02 −10, 12-03 −15, 12-04 −10, 12-07 −10; 12-08 is
        // the session itself (excluded).
        let cdi = vec![
            (d("2026-12-01"), 13.75),
            (d("2026-12-02"), 14.15),
            (d("2026-12-03"), 14.10),
            (d("2026-12-04"), 14.15),
            (d("2026-12-07"), 14.15),
            (d("2026-12-08"), 0.0),
        ];
        // Five pairs 12-01..12-07: sorted −50, −15, −10, −10, −10 → median −10.
        let s = spread_bp(d0, &cdi, &target).unwrap();
        close(s.bp, -10.0);
        assert_eq!(s.dates.len(), 5);
        assert_eq!(s.dates[0], d("2026-12-07"));
        // Four pairs (drop 12-07): −50, −15, −10, −10 → mean of the middle (−15, −10) = −12.5.
        let s = spread_bp(d0, &cdi[..4], &target).unwrap();
        close(s.bp, -12.5);
        // Two pairs: no spread, never a default.
        assert_eq!(
            spread_bp(d0, &cdi[..2], &target),
            Err(SpreadError::InsufficientPairs { found: 2 })
        );
        // CDI dates before any target row have no pair.
        let late_target = vec![(d("2026-12-03"), 14.25)];
        assert_eq!(
            spread_bp(d0, &cdi[..3], &late_target),
            Err(SpreadError::InsufficientPairs { found: 1 })
        );
    }

    #[test]
    fn flat_curve_prices_holds_everywhere() {
        // DI 14.15 flat, target 14.25, s = −10 bp ⇒ every target 14.25, every move 0.
        let p = implied_path(&PathInput {
            vertices: vec![
                Vertex {
                    du: 20,
                    rate: 14.15,
                },
                Vertex {
                    du: 40,
                    rate: 14.15,
                },
            ],
            meetings: vec![10, 30],
            target_0: 14.25,
            spread_bp: -10.0,
            horizon_du: None,
        })
        .unwrap();
        close(p.cdi_0, 14.15);
        for m in &p.meetings {
            close(solved(m).target, 14.25);
            close(solved(m).move_bp.unwrap(), 0.0);
            assert_eq!(solved(m).steps[0].p_lo, 1.0);
        }
        assert_eq!(solved(&p.meetings[0]).solved_from, (0, 20));
        assert_eq!(solved(&p.meetings[1]).solved_from, (20, 40));
    }

    #[test]
    fn half_interval_step_is_solved_in_closed_form() {
        // CDI_0 = 10 % (target 10.10, s = −10), meeting effective at DU 10, vertex DI 11 %
        // at DU 20: 1.11^(20/252) = 1.10^(10/252)·(1 + c)^(10/252)
        // ⇒ 1 + c = 1.11² / 1.10 = 1.2321 / 1.10 = 1.120090909…
        // ⇒ c = 12.0090909… %, target = c + 0.10 = 12.1090909… %,
        //   move = (12.1090909… − 10.10) × 100 = 200.90909… bp.
        let p = implied_path(&PathInput {
            vertices: vec![Vertex { du: 20, rate: 11.0 }],
            meetings: vec![10],
            target_0: 10.10,
            spread_bp: -10.0,
            horizon_du: None,
        })
        .unwrap();
        let m = solved(&p.meetings[0]);
        close(m.cdi, (1.2321 / 1.10 - 1.0) * 100.0);
        close(m.cdi, 12.009_090_909_090_9);
        close(m.target, 12.109_090_909_090_9);
        close(m.move_bp.unwrap(), 200.909_090_909_09);
        assert!(!m.implausible);
        // 200.909 bp on the 25 grid: lo 200, hi 225, P(hi) = 0.909/25 = 0.0364.
        assert_eq!(m.steps[0].lo_bp, 200.0);
        assert_eq!(m.steps[0].p_hi, 0.0364);
        assert_eq!(m.steps[0].p_lo, 0.9636);
    }

    #[test]
    fn a_two_meeting_path_round_trips_and_reports_residuals() {
        // Regimes: CDI_0 14.15 to DU 10, 13.90 to DU 30, 13.40 after. Vertices every 20 DU
        // to 80, generated from those levels; s = −10, target_0 14.25.
        let regimes = [(0, 10, 14.15), (10, 30, 13.90), (30, i32::MAX, 13.40)];
        let vertices: Vec<Vertex> = [20, 40, 60, 80]
            .iter()
            .map(|du| Vertex {
                du: *du,
                rate: di_rate(*du, &regimes),
            })
            .collect();
        let input = PathInput {
            vertices,
            meetings: vec![10, 30],
            target_0: 14.25,
            spread_bp: -10.0,
            horizon_du: None,
        };
        let p = implied_path(&input).unwrap();
        // Deterministic: the vertex order does not matter, bit for bit.
        let mut reversed = input.clone();
        reversed.vertices.reverse();
        assert_eq!(implied_path(&reversed).unwrap(), p);
        let (m1, m2) = (solved(&p.meetings[0]), solved(&p.meetings[1]));
        close(m1.target, 14.0);
        close(m1.move_bp.unwrap(), -25.0);
        close(m2.target, 13.5);
        close(m2.move_bp.unwrap(), -50.0);
        // Regime 2 is the only unknown of (40, 60) and (60, 80) in pass 1 (20 DU each):
        // the earlier interval wins; (20, 40) and (60, 80) end up as zero residuals.
        assert_eq!(m2.solved_from, (40, 60));
        assert_eq!(m1.solved_from, (0, 20));
        assert_eq!(p.residuals.len(), 2);
        assert!(p.residuals.iter().all(|r| r.bp.abs() < 1e-8));
        // −25 exactly: certain on the 25 grid; on the 50 grid lo −50, P(hi = 0) = 0.5.
        assert_eq!((m1.steps[0].lo_bp, m1.steps[0].p_lo), (-25.0, 1.0));
        assert_eq!((m1.steps[1].lo_bp, m1.steps[1].p_hi), (-50.0, 0.5));
    }

    #[test]
    fn typed_indeterminacy_per_meeting() {
        let flat = |du| Vertex { du, rate: 14.15 };
        // Two meetings inside the only interval: neither is identified.
        let p = implied_path(&PathInput {
            vertices: vec![flat(20)],
            meetings: vec![5, 10],
            target_0: 14.25,
            spread_bp: -10.0,
            horizon_du: None,
        })
        .unwrap();
        assert!(p
            .meetings
            .iter()
            .all(|m| m.result == Err(MeetingReason::MultipleMeetingsBetweenVertices)));
        // Same effective day: the earlier one has no regime; the later one is solved.
        let p = implied_path(&PathInput {
            vertices: vec![flat(20)],
            meetings: vec![10, 10],
            target_0: 14.25,
            spread_bp: -10.0,
            horizon_du: None,
        })
        .unwrap();
        assert_eq!(p.meetings[0].result, Err(MeetingReason::ZeroDuRegime));
        let later = solved(&p.meetings[1]);
        close(later.target, 14.25);
        // The previous target is indeterminate, so the move is too.
        assert!(later.move_bp.is_none() && later.steps.is_empty());
        // A meeting at or after the last vertex.
        let p = implied_path(&PathInput {
            vertices: vec![flat(20)],
            meetings: vec![10, 20],
            target_0: 14.25,
            spread_bp: -10.0,
            horizon_du: None,
        })
        .unwrap();
        assert!(p.meetings[0].result.is_ok());
        assert_eq!(
            p.meetings[1].result,
            Err(MeetingReason::NoVertexAfterMeeting)
        );
    }

    #[test]
    fn horizon_excludes_vertices_beyond_the_schedule() {
        let input = PathInput {
            vertices: vec![
                Vertex {
                    du: 20,
                    rate: 14.15,
                },
                Vertex {
                    du: 300,
                    rate: 13.0,
                },
            ],
            meetings: vec![10],
            target_0: 14.25,
            spread_bp: -10.0,
            horizon_du: Some(250),
        };
        let p = implied_path(&input).unwrap();
        assert_eq!(p.excluded_du, vec![300]);
        assert!(p.residuals.is_empty());
        let none = PathInput {
            horizon_du: Some(10),
            ..input.clone()
        };
        assert_eq!(implied_path(&none), Err(PathError::NoVertexWithinHorizon));
        let dup = PathInput {
            vertices: vec![
                Vertex {
                    du: 20,
                    rate: 14.15,
                },
                Vertex { du: 20, rate: 14.0 },
            ],
            ..input
        };
        assert_eq!(implied_path(&dup), Err(PathError::DuplicateVertex));
    }

    #[test]
    fn large_moves_carry_no_probabilities() {
        // CDI_0 10 %, DI 20 % to DU 20 with the meeting at DU 10 ⇒ c ≈ 30.9 %: implausible.
        let p = implied_path(&PathInput {
            vertices: vec![Vertex { du: 20, rate: 20.0 }],
            meetings: vec![10],
            target_0: 10.10,
            spread_bp: -10.0,
            horizon_du: None,
        })
        .unwrap();
        let m = solved(&p.meetings[0]);
        assert!(m.implausible && m.steps.is_empty());
    }

    #[test]
    fn two_point_convention() {
        // Δ = −35: 25 grid lo −50, hi −25, P(hi) = 15/25 = 0.6; 50 grid lo −50, hi 0,
        // P(hi) = 15/50 = 0.3.
        let p = two_point(-35.0, 25.0).unwrap();
        assert_eq!((p.lo_bp, p.hi_bp, p.p_lo, p.p_hi), (-50.0, -25.0, 0.4, 0.6));
        let p = two_point(-35.0, 50.0).unwrap();
        assert_eq!((p.lo_bp, p.hi_bp, p.p_lo, p.p_hi), (-50.0, 0.0, 0.7, 0.3));
        // A rounding error off the grid snaps to it.
        let p = two_point(-25.000_000_000_01, 25.0).unwrap();
        assert_eq!((p.lo_bp, p.p_lo), (-25.0, 1.0));
        assert!(two_point(10.0, 10.0).is_none());
        assert!(two_point(f64::NAN, 25.0).is_none());
    }

    #[test]
    fn survey_premium() {
        let d0 = d("2026-12-08");
        // Implied 14.00 vs median 14.25 ⇒ −25 bp (the market prices more easing).
        close(
            prem_bp(Some(14.0), Some((d("2026-12-04"), 14.25)), d0).unwrap(),
            -25.0,
        );
        close(
            prem_bp(Some(13.75), Some((d("2026-11-30"), 13.5)), d0).unwrap(),
            25.0,
        );
        assert_eq!(
            prem_bp(Some(14.0), Some((d("2026-11-29"), 14.25)), d0),
            Err(PremReason::StaleSurvey)
        );
        assert_eq!(
            prem_bp(Some(14.0), None, d0),
            Err(PremReason::SurveyUnavailable)
        );
        assert_eq!(
            prem_bp(None, Some((d("2026-12-04"), 14.25)), d0),
            Err(PremReason::TargetIndeterminate)
        );
    }
}
