//! FiscalData endpoint catalogue and release-program rules (SPEC-0034 §4.2.4, §4.9).
//!
//! Assumption A:
//! - `fiscal.dts` (Daily Treasury Statement) and `fiscal.mts` (Monthly Treasury Statement)
//!   follow scheduled Treasury releases; no supplier provides them yet (X-31-b), so they
//!   fall back to capture evidence (rule C) until X-31-b lands.
//! - Debt to the Penny (`fiscal:dtp/*`) and Average Interest Rates (`fiscal:air/*`) have
//!   no release program and always use capture evidence (rule C).

use crate::macro_us::common::attribution::RevisionClass;
use crate::macro_us::common::ids::{DtpField, FiscalEndpoint, FiscalKey, Mts1Field};
use crate::macro_us::common::meta::MetaNote;
use crate::macro_us::common::period::UsFrequency;
use crate::macro_us::common::release::{ReleaseProgramId, FISCAL_DTS, FISCAL_MTS};

/// Endpoint metadata for one FiscalData table (§4.9.1).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct EndpointSpec {
    /// Relative path under `BASE`.
    pub path: &'static str,
    /// Stable sort parameter (§4.9.1).
    pub sort: &'static str,
    /// Official dataset title used in attribution strings (§4.5.4).
    pub dataset_title: &'static str,
}

/// Returns the URL path, sort order and dataset title for `endpoint`.
#[must_use]
pub const fn endpoint_spec(endpoint: FiscalEndpoint) -> EndpointSpec {
    match endpoint {
        FiscalEndpoint::DebtToPenny => EndpointSpec {
            path: "v2/accounting/od/debt_to_penny",
            sort: "record_date",
            dataset_title: "Debt to the Penny",
        },
        FiscalEndpoint::DtsOperatingCashBalance => EndpointSpec {
            path: "v1/accounting/dts/operating_cash_balance",
            sort: "record_date,account_type",
            dataset_title: "Daily Treasury Statement",
        },
        FiscalEndpoint::AvgInterestRates => EndpointSpec {
            path: "v2/accounting/od/avg_interest_rates",
            sort: "record_date,src_line_nbr",
            dataset_title: "Average Interest Rates on U.S. Treasury Securities",
        },
        FiscalEndpoint::MtsTable1 => EndpointSpec {
            path: "v1/accounting/mts/mts_table_1",
            sort: "record_date,src_line_nbr",
            dataset_title: "Monthly Treasury Statement",
        },
    }
}

/// Frequency of a FiscalData key (§4.2.4).
#[must_use]
pub const fn frequency_of(key: &FiscalKey) -> UsFrequency {
    match key {
        FiscalKey::Dtp(_) | FiscalKey::DtsTgaClose => UsFrequency::D,
        FiscalKey::Air { .. } | FiscalKey::Mts1(_) => UsFrequency::M,
    }
}

/// Native unit string of a FiscalData key (§4.2.4).
#[must_use]
pub const fn unit_of(key: &FiscalKey) -> &'static str {
    match key {
        FiscalKey::Dtp(_) | FiscalKey::Mts1(_) => "USD",
        FiscalKey::DtsTgaClose => "USD millions",
        FiscalKey::Air { .. } => "percent",
    }
}

/// Revision class of a FiscalData key (§4.9.4).
#[must_use]
pub const fn revision_class_of(key: &FiscalKey) -> RevisionClass {
    match key {
        FiscalKey::Mts1(_) => RevisionClass::FrozenPerPublication,
        FiscalKey::Dtp(_) | FiscalKey::DtsTgaClose | FiscalKey::Air { .. } => {
            RevisionClass::Revisable
        }
    }
}

/// Release programs governing a FiscalData key (§4.9.4).
#[must_use]
pub fn programs_of(key: &FiscalKey) -> Vec<ReleaseProgramId> {
    match key {
        FiscalKey::DtsTgaClose => vec![FISCAL_DTS],
        FiscalKey::Mts1(_) => vec![FISCAL_MTS],
        FiscalKey::Dtp(_) | FiscalKey::Air { .. } => Vec::new(),
    }
}

/// Human label for a FiscalData key.
#[must_use]
pub fn label_of(key: &FiscalKey) -> String {
    match key {
        FiscalKey::Dtp(DtpField::Total) => "Total Public Debt Outstanding".to_owned(),
        FiscalKey::Dtp(DtpField::Public) => "Debt Held by the Public".to_owned(),
        FiscalKey::Dtp(DtpField::Intragov) => "Intragovernmental Holdings".to_owned(),
        FiscalKey::DtsTgaClose => "Treasury General Account Closing Balance".to_owned(),
        FiscalKey::Air {
            security_type,
            security_desc,
        } => format!("Average Interest Rate ({security_type}/{security_desc})"),
        FiscalKey::Mts1(Mts1Field::Receipts) => "MTS Table 1 Gross Receipts".to_owned(),
        FiscalKey::Mts1(Mts1Field::Outlays) => "MTS Table 1 Gross Outlays".to_owned(),
        FiscalKey::Mts1(Mts1Field::Deficit) => "MTS Table 1 Deficit or Surplus".to_owned(),
    }
}

/// Caveat notes attached to a FiscalData key (§4.9.2, §4.9.4).
#[must_use]
pub fn notes_of(key: &FiscalKey) -> Vec<MetaNote> {
    match key {
        FiscalKey::Dtp(_) => vec![MetaNote::DtpMixedFrequencyBefore2005],
        FiscalKey::DtsTgaClose => vec![MetaNote::DtsTtlExcludedBefore2008],
        FiscalKey::Air { security_desc, .. } => {
            if security_desc == "total" || security_desc.starts_with("total_") {
                vec![MetaNote::TotalsExcludeTipsFrn]
            } else {
                Vec::new()
            }
        }
        FiscalKey::Mts1(_) => vec![MetaNote::DeficitPositive],
    }
}
