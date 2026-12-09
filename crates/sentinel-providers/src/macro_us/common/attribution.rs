//! Bitemporal `known_at` attribution rules (Rule D3, SPEC-0034 §4.4, §4.5.5).
//!
//! # Assumption A and why every rule is conservative (proof sketch)
//!
//! **Assumption A** has two parts:
//! - **A(a) (release instants).** Values of a program change only at the program's
//!   scheduled release instants.
//! - **A(b) (calendar completeness).** Every release of the program with an instant
//!   `<= C` appears in the supplier's calendar view at `C` (R1–R3) as the latest
//!   non-terminal version of its event, either as a confirmed event (R4) or as a
//!   `pending` instant.
//!
//! **Conservativeness proof sketch (§4.4.2):**
//! - **Rule F (frozen publication).** The row's value is the content of publication `k`.
//!   Under assumption A, `k` became public at the confirmed, non-terminal, latest
//!   scheduled instant `e.released_at` of the event that names `k` (R1–R4). A superseded
//!   or cancelled instant never reaches the fold. Taking the max over duplicate events is
//!   never earlier than the real release. Skipping an older publication (F(b)) emits
//!   nothing, so it cannot date anything early.
//! - **Rule L (latest release).** Take a value that is new (no `P`) or changed since the
//!   last sighting `L = P.last_seen < R*`. By A(a), it became public at some release
//!   `T <= C` of the series' programs (and `T > L` when `P` exists). By A(b), every
//!   release with an instant in `(R*, C]` is in the calendar view at `C`, either as a
//!   confirmed event or as a `pending` instant. There is no confirmed event in `(R*, C]`,
//!   because `R*` is the largest confirmed instant `<= C`. There is no pending instant in
//!   `(R*, C]`, because rule L checks that. So no release lies in `(R*, C]`, and
//!   `T <= R*`. The label `R*` is therefore never earlier than the true publication; a
//!   later label is allowed.
//! - **Rule F(c).** A conflict shows that A is false for that publication, so it never
//!   reaches rule L, and rule C dates it at the capture.
//! - **Rule C.** `C` itself is an upper bound (D3: `captured_at`).

use jiff::{SignedDuration, Timestamp};

use super::release::{is_any_program, ReleaseEvent, ReleaseProgramId};
use crate::vintage::KnownAtBasis;

/// Revision behaviour of a series (§4.4.1).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum RevisionClass {
    /// Values may be revised in subsequent releases (BLS, BEA, EIA, FiscalData DTP/DTS/AIR).
    Revisable,
    /// Each publication is frozen once issued (CFTC COT, FiscalData MTS reports).
    FrozenPerPublication,
}

/// How a `New` segment's `known_at` was attributed (§4.4.1, §4.4.3).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum KnownAtEvidence {
    /// Rule F: confirmed calendar event matching the row's `pub_key` (vintage tag `.f`).
    CalendarReference,
    /// Rule L: latest confirmed release within `max_gap` with no pending release after it
    /// (vintage tag `.l`).
    CalendarLatest,
    /// Rule C: capture instant fallback (vintage tag `.c`).
    Capture,
}

impl KnownAtEvidence {
    /// Tag suffix appended to `provider_id` in `vintage_id` (§4.4.3).
    #[must_use]
    pub const fn tag_suffix(self) -> &'static str {
        match self {
            Self::CalendarReference => ".f",
            Self::CalendarLatest => ".l",
            Self::Capture => ".c",
        }
    }

    /// Stable diagnostics key.
    #[must_use]
    pub const fn diag_key(self) -> &'static str {
        match self {
            Self::CalendarReference => "calendar_reference",
            Self::CalendarLatest => "calendar_latest",
            Self::Capture => "capture",
        }
    }

    /// Mapping to SPEC-0028's [`KnownAtBasis`] (§4.4.1).
    #[must_use]
    pub const fn basis(self) -> KnownAtBasis {
        match self {
            Self::Capture => KnownAtBasis::Fetch,
            Self::CalendarReference | Self::CalendarLatest => KnownAtBasis::Official,
        }
    }
}

/// Release evidence context passed to [`super::fold::fold_us_capture`] (§4.4.1).
#[derive(Debug, Clone)]
pub struct EvidenceCtx<'a> {
    /// Provider id used as vintage tag base (`"bls"`, `"bea"`, `"eia"`, `"fiscal_data"`, `"cftc_cot"`).
    pub provider_id: &'static str,
    /// Revision class of the series.
    pub class: RevisionClass,
    /// Programs governing this series (empty = capture-only).
    pub programs: &'a [ReleaseProgramId],
    /// Union of confirmed events for `programs` (`as_of = C`), sorted ascending by `released_at`.
    pub releases: &'a [ReleaseEvent],
    /// Union of unconfirmed instants for `programs` (`as_of = C`), sorted ascending.
    pub pending: &'a [Timestamp],
    /// Smallest `max_gap` across `programs`.
    pub max_gap: SignedDuration,
}

/// Binary-search Rule L lookup over sorted `releases` and `pending` (`O(log n)`, §4.4.2, §5).
///
/// Returns `Some(R*)` when:
/// - `R*` is the largest `e.released_at <= captured_at` in `releases`;
/// - `captured_at - R* <= max_gap`;
/// - `prior_last_seen` is `None` or `< R*`;
/// - no `t` in `pending` satisfies `R* < t <= captured_at`.
#[must_use]
pub fn lookup_rule_l(
    releases: &[ReleaseEvent],
    pending: &[Timestamp],
    max_gap: SignedDuration,
    captured_at: Timestamp,
    prior_last_seen: Option<Timestamp>,
) -> Option<Timestamp> {
    let idx = releases.partition_point(|e| e.released_at <= captured_at);
    if idx == 0 {
        return None;
    }
    let r_star = releases[idx - 1].released_at;
    if captured_at.duration_since(r_star) > max_gap {
        return None;
    }
    if prior_last_seen.is_some_and(|ls| ls >= r_star) {
        return None;
    }
    let p_idx = pending.partition_point(|&t| t <= r_star);
    if pending.get(p_idx).is_some_and(|&t| t <= captured_at) {
        return None;
    }
    Some(r_star)
}

/// True when some confirmed release of `programs` (excluding agency-wide `.any` programs)
/// happened at or before `now - 2h` and no successful capture of the series has completed
/// at or after that release (§4.5.5).
#[must_use]
pub fn is_late(
    programs: &[ReleaseProgramId],
    releases: &[ReleaseEvent],
    last_capture: Option<Timestamp>,
    now: Timestamp,
) -> bool {
    if programs.is_empty() || !programs.iter().any(|&p| !is_any_program(p)) {
        return false;
    }
    let Ok(cutoff) = now.checked_sub(SignedDuration::from_hours(2)) else {
        return false;
    };
    releases.iter().any(|ev| {
        !is_any_program(ev.program)
            && programs.contains(&ev.program)
            && ev.released_at <= cutoff
            && last_capture.is_none_or(|lc| lc < ev.released_at)
    })
}
