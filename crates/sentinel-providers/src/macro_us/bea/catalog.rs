//! BEA release-program mapping (SPEC-0034 §4.3.2, §4.8).
//!
//! Assumption A: NIPA and NIUnderlyingDetail tables change only on BEA scheduled release
//! instants, and the supplier's calendar view at `C` lists every BEA release `<= C`.
//! Because BEA iCalendar entries carry no stable per-table program identifier and NIPA
//! tables can revise across multiple release titles (e.g. corporate profits or annual
//! updates), every BEA series uses the agency-wide `bea.any` program (§4.3.2). Extra
//! agency events only move `R*` later, which is conservative.

use crate::macro_us::common::release::{ReleaseProgramId, BEA_ANY};

/// Every NIPA and NIUnderlyingDetail series uses `bea.any`.
pub const BEA_PROGRAMS: [ReleaseProgramId; 1] = [BEA_ANY];
