//! CFTC Commitments of Traders dataset ids and official Socrata column map
//! (SPEC-0034 §4.10.1, §4.10.2).
//!
//! Assumption A: CFTC states historical COT data is not updated once published
//! (`FrozenPerPublication`). Holiday-delayed releases are listed in the official schedule
//! (`cftc.cot`, `reference` = as-of Tuesday); no supplier provides it yet (X-31-b), so
//! rows fall back to capture evidence (rule C) until X-31-b lands.

use crate::macro_us::common::ids::{CftcCategory, CftcMeasure, CftcReport, CftcSide, CftcVariant};
use crate::macro_us::common::release::{ReleaseProgramId, CFTC_COT};

/// Release program governing every CFTC COT series.
pub const CFTC_PROGRAMS: [ReleaseProgramId; 1] = [CFTC_COT];

/// Official Socrata resource id for `(report, variant)` (§4.10.1).
#[must_use]
pub const fn dataset_id(report: CftcReport, variant: CftcVariant) -> &'static str {
    match (report, variant) {
        (CftcReport::Legacy, CftcVariant::Fo) => "6dca-aqww",
        (CftcReport::Legacy, CftcVariant::Fc) => "jun7-fc8e",
        (CftcReport::Disagg, CftcVariant::Fo) => "72hh-3qpy",
        (CftcReport::Disagg, CftcVariant::Fc) => "kh3c-gbw2",
        (CftcReport::Tff, CftcVariant::Fo) => "gpe5-46if",
        (CftcReport::Tff, CftcVariant::Fc) => "yw9f-hn96",
    }
}

/// Official Socrata column names for one `(report, category)` pair (§4.10.2),
/// preserving irregular spellings (`noncomm_postions_spread_all`, `swap__positions_*`,
/// `tot_rept_positions_short`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CategoryColumns {
    /// Trader category.
    pub category: CftcCategory,
    /// Official long column name.
    pub long: &'static str,
    /// Official short column name.
    pub short: &'static str,
    /// Official spread column name, if defined for this category.
    pub spread: Option<&'static str>,
}

/// Legacy report categories and exact column spellings (§4.10.2).
pub const LEGACY_CATEGORIES: [CategoryColumns; 4] = [
    CategoryColumns {
        category: CftcCategory::Noncomm,
        long: "noncomm_positions_long_all",
        short: "noncomm_positions_short_all",
        spread: Some("noncomm_postions_spread_all"),
    },
    CategoryColumns {
        category: CftcCategory::Comm,
        long: "comm_positions_long_all",
        short: "comm_positions_short_all",
        spread: None,
    },
    CategoryColumns {
        category: CftcCategory::Nonrept,
        long: "nonrept_positions_long_all",
        short: "nonrept_positions_short_all",
        spread: None,
    },
    CategoryColumns {
        category: CftcCategory::TotRept,
        long: "tot_rept_positions_long_all",
        short: "tot_rept_positions_short",
        spread: None,
    },
];

/// Disaggregated report categories and exact column spellings (§4.10.2).
pub const DISAGG_CATEGORIES: [CategoryColumns; 6] = [
    CategoryColumns {
        category: CftcCategory::ProdMerc,
        long: "prod_merc_positions_long",
        short: "prod_merc_positions_short",
        spread: None,
    },
    CategoryColumns {
        category: CftcCategory::Swap,
        long: "swap_positions_long_all",
        short: "swap__positions_short_all",
        spread: Some("swap__positions_spread_all"),
    },
    CategoryColumns {
        category: CftcCategory::MMoney,
        long: "m_money_positions_long_all",
        short: "m_money_positions_short_all",
        spread: Some("m_money_positions_spread"),
    },
    CategoryColumns {
        category: CftcCategory::OtherRept,
        long: "other_rept_positions_long",
        short: "other_rept_positions_short",
        spread: Some("other_rept_positions_spread"),
    },
    CategoryColumns {
        category: CftcCategory::Nonrept,
        long: "nonrept_positions_long_all",
        short: "nonrept_positions_short_all",
        spread: None,
    },
    CategoryColumns {
        category: CftcCategory::TotRept,
        long: "tot_rept_positions_long_all",
        short: "tot_rept_positions_short",
        spread: None,
    },
];

/// TFF report categories and exact column spellings (§4.10.2).
pub const TFF_CATEGORIES: [CategoryColumns; 6] = [
    CategoryColumns {
        category: CftcCategory::Dealer,
        long: "dealer_positions_long_all",
        short: "dealer_positions_short_all",
        spread: Some("dealer_positions_spread_all"),
    },
    CategoryColumns {
        category: CftcCategory::AssetMgr,
        long: "asset_mgr_positions_long",
        short: "asset_mgr_positions_short",
        spread: Some("asset_mgr_positions_spread"),
    },
    CategoryColumns {
        category: CftcCategory::LevMoney,
        long: "lev_money_positions_long",
        short: "lev_money_positions_short",
        spread: Some("lev_money_positions_spread"),
    },
    CategoryColumns {
        category: CftcCategory::OtherRept,
        long: "other_rept_positions_long",
        short: "other_rept_positions_short",
        spread: Some("other_rept_positions_spread"),
    },
    CategoryColumns {
        category: CftcCategory::Nonrept,
        long: "nonrept_positions_long_all",
        short: "nonrept_positions_short_all",
        spread: None,
    },
    CategoryColumns {
        category: CftcCategory::TotRept,
        long: "tot_rept_positions_long_all",
        short: "tot_rept_positions_short",
        spread: None,
    },
];

/// Category definitions for `report`.
#[must_use]
pub const fn categories_for(report: CftcReport) -> &'static [CategoryColumns] {
    match report {
        CftcReport::Legacy => &LEGACY_CATEGORIES,
        CftcReport::Disagg => &DISAGG_CATEGORIES,
        CftcReport::Tff => &TFF_CATEGORIES,
    }
}

/// Official columns required to compute `measure` for `report` (excluding always-selected
/// base columns `report_date_as_yyyy_mm_dd`, `market_and_exchange_names`, `contract_units`,
/// `open_interest_all`).
#[must_use]
pub fn columns_for_measure(report: CftcReport, measure: CftcMeasure) -> Vec<&'static str> {
    let CftcMeasure::Category { category, side } = measure else {
        return Vec::new();
    };
    let Some(cols) = categories_for(report)
        .iter()
        .find(|c| c.category == category)
    else {
        return Vec::new();
    };
    match side {
        CftcSide::Long => vec![cols.long],
        CftcSide::Short => vec![cols.short],
        CftcSide::Spread => cols.spread.into_iter().collect(),
        CftcSide::Net | CftcSide::NetPctOi => vec![cols.long, cols.short],
    }
}
