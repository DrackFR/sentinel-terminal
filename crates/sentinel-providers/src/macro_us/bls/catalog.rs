//! Curated BLS series-id to release-program catalogue and seasonal helper (SPEC-0034 §4.7).
//!
//! Assumption A: values of the mapped BLS programs change only at their scheduled release
//! instants, and the supplier's calendar view at `C` lists every release `<= C` (confirmed
//! or `pending`). Unlisted BLS ids fall back to `bls.any`, which is conservative under
//! Assumption A because the latest agency-wide release `<= C` is never earlier than the
//! series' own release. No out-of-calendar BLS revision channel is documented on the
//! consulted pages.

use crate::macro_us::common::meta::Seasonal;
use crate::macro_us::common::release::{
    ReleaseProgramId, BLS_ANY, BLS_CPI, BLS_ECI, BLS_EMPSIT, BLS_JOLTS, BLS_MXP, BLS_PPI,
    BLS_PRODUCTIVITY,
};

/// Closed 18-entry mapping from native BLS series id to specific release program (§4.7).
pub const BLS_CATALOG: [(&str, ReleaseProgramId); 18] = [
    ("CUUR0000SA0", BLS_CPI),
    ("CUSR0000SA0", BLS_CPI),
    ("CUUR0000SA0L1E", BLS_CPI),
    ("CUSR0000SA0L1E", BLS_CPI),
    ("CWUR0000SA0", BLS_CPI),
    ("SUUR0000SA0", BLS_CPI),
    ("CES0000000001", BLS_EMPSIT),
    ("CES0500000002", BLS_EMPSIT),
    ("CES0500000003", BLS_EMPSIT),
    ("LNS14000000", BLS_EMPSIT),
    ("LNS11300000", BLS_EMPSIT),
    ("LNS12300000", BLS_EMPSIT),
    ("JTS000000000000000JOL", BLS_JOLTS),
    ("WPUFD4", BLS_PPI),
    ("WPSFD4", BLS_PPI),
    ("CIU2010000000000A", BLS_ECI),
    ("PRS85006092", BLS_PRODUCTIVITY),
    ("EIUIR", BLS_MXP),
];

/// Returns the release program governing `native_id` (curated program, or `bls.any`).
#[must_use]
pub fn program_for(native_id: &str) -> ReleaseProgramId {
    BLS_CATALOG
        .iter()
        .find(|&&(id, _)| id == native_id)
        .map_or(BLS_ANY, |&(_, prog)| prog)
}

/// Seasonal flag derived from the 3rd character of `CU`/`CW`/`SU` series ids (§4.7).
/// Other surveys return [`Seasonal::Unknown`] because keyless v1 omits `catalog`.
#[must_use]
pub fn seasonal_for(native_id: &str) -> Seasonal {
    let b = native_id.as_bytes();
    if b.len() >= 3 && matches!(&b[0..2], b"CU" | b"CW" | b"SU") {
        match b[2] {
            b'S' => Seasonal::Adjusted,
            b'U' => Seasonal::NotAdjusted,
            _ => Seasonal::Unknown,
        }
    } else {
        Seasonal::Unknown
    }
}
