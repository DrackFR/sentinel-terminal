//! EIA release-program catalogue and per-series redistribution classifier
//! (SPEC-0034 §4.3.2, §4.11.2, §4.11.4).
//!
//! Assumption A: WPSR (`eia.wpsr`) and Gasoline/Diesel (`eia.gasdiesel`) series update
//! within two hours of their scheduled release instants; their `max_gap` is restricted to
//! 3 hours to bound exposure to undocumented same-day errata. WNGSR series (such as
//! `NG.NW2_EPG0_SWO_R48_BCF.W`) have documented out-of-cycle revisions at 2:00 p.m. ET,
//! which break Assumption A; therefore no `eia.wngsr` program exists and all other EIA
//! series use capture evidence (rule C).

use crate::macro_us::common::meta::RedistributionClass;
use crate::macro_us::common::release::{ReleaseProgramId, EIA_GASDIESEL, EIA_WPSR};

/// Closed 9-entry mapping from EIA legacy series id to release program (§4.11.4).
pub const EIA_CATALOG: [(&str, ReleaseProgramId); 9] = [
    ("PET.WCESTUS1.W", EIA_WPSR),
    ("PET.WCSSTUS1.W", EIA_WPSR),
    ("PET.WCRFPUS2.W", EIA_WPSR),
    ("PET.WPULEUS3.W", EIA_WPSR),
    ("PET.W_EPC0_SAX_YCUOK_MBBL.W", EIA_WPSR),
    ("PET.WGTSTUS1.W", EIA_WPSR),
    ("PET.WDISTUS1.W", EIA_WPSR),
    ("PET.EMM_EPMR_PTE_NUS_DPG.W", EIA_GASDIESEL),
    ("PET.EMD_EPD2D_PTE_NUS_DPG.W", EIA_GASDIESEL),
];

/// Series prefixes always classified as `ThirdPartyRestricted` across all frequencies (§4.11.2).
pub const RESTRICTED_ID_PREFIXES: [&str; 3] = ["PET.RWTC.", "PET.RBRTE.", "NG.RNGWHHD."];

/// EIA v2 routes carrying third-party price data (§4.11.2).
pub const RESTRICTED_ROUTE_PREFIXES: [&str; 3] = [
    "petroleum/pri/spt",
    "petroleum/pri/fut",
    "natural-gas/pri/fut",
];

/// Returns the release program for `series_id`, or `None` (rule C) when unlisted (§4.11.4).
#[must_use]
pub fn program_for(series_id: &str) -> Option<ReleaseProgramId> {
    EIA_CATALOG
        .iter()
        .find(|&&(id, _)| id == series_id)
        .map(|&(_, prog)| prog)
}

/// Whether `series_id` matches one of `RESTRICTED_IDS` (§4.11.2).
#[must_use]
pub fn is_restricted_id(series_id: &str) -> bool {
    RESTRICTED_ID_PREFIXES
        .iter()
        .any(|prefix| series_id.starts_with(prefix))
}

/// Validates an EIA v2 `request.route` string (`^[a-z0-9-]+(/[a-z0-9-]+)*$`, §4.11.1).
#[must_use]
pub fn is_valid_route(route: &str) -> bool {
    if route.is_empty() || route.len() > 128 {
        return false;
    }
    route.split('/').all(|seg| {
        !seg.is_empty()
            && seg
                .bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
    })
}

/// Per-series redistribution classification on the API path (§4.11.2).
#[must_use]
pub fn classify_api_redistribution(
    series_id: &str,
    valid_route: Option<&str>,
) -> RedistributionClass {
    if is_restricted_id(series_id) {
        return RedistributionClass::ThirdPartyRestricted;
    }
    if let Some(route) = valid_route {
        if RESTRICTED_ROUTE_PREFIXES
            .iter()
            .any(|p| route.starts_with(p))
        {
            return RedistributionClass::ThirdPartyRestricted;
        }
        RedistributionClass::PublicDomainAttribution
    } else {
        RedistributionClass::Unverified
    }
}

/// Per-series redistribution classification on the bulk path (§4.11.2).
#[must_use]
pub fn classify_bulk_redistribution(
    series_id: &str,
    copyright: Option<&str>,
) -> RedistributionClass {
    if is_restricted_id(series_id) {
        return RedistributionClass::ThirdPartyRestricted;
    }
    if let Some(copy) = copyright {
        let trimmed = copy.trim();
        if !trimmed.is_empty()
            && !trimmed.eq_ignore_ascii_case("none")
            && !trimmed.eq_ignore_ascii_case("public domain")
        {
            return RedistributionClass::ThirdPartyRestricted;
        }
    }
    RedistributionClass::PublicDomainAttribution
}
