//! Per-series S6 rules, attribution strings and geo lists (SPEC-0033 §4.1, §4.3.4,
//! §4.6.5, §4.7.4, §4.8.5, §4.9.4, §4.10.4).
//!
//! Export classes only ever **narrow**: a series can be stricter than its manifest,
//! never looser. The attribution templates equal the `terms.toml` `attribution`
//! values (asserted by a test).

/// Redistribution class of one series. Mirrors SPEC-0028 §4.3.2 names (X-02 moves it
/// to core).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum ExportClass {
    /// Free to export.
    Allowed,
    /// Export with the attribution text.
    AttributionRequired,
    /// Private analysis only.
    PersonalUse,
    /// Never exported.
    Forbidden,
}

impl ExportClass {
    /// The snake-case name used in `terms.toml` and `providers.toml`.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Allowed => "allowed",
            Self::AttributionRequired => "attribution_required",
            Self::PersonalUse => "personal_use",
            Self::Forbidden => "forbidden",
        }
    }

    /// The stricter of two classes.
    #[must_use]
    pub fn narrow(self, other: Self) -> Self {
        self.max(other)
    }
}

/// Licence of one series (carried on every `SeriesCapture`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SeriesLicence {
    /// SPDX id or `LicenseRef-*`.
    pub licence: String,
    /// Export class (never looser than the manifest).
    pub export_class: ExportClass,
    /// Share-alike obligation.
    pub share_alike: bool,
    /// Exact user-facing attribution.
    pub attribution: String,
    /// Stable restriction ids that apply to this series.
    pub restrictions: Vec<&'static str>,
}

/// `terms.toml` attribution template of `worldbank`.
pub const WB_ATTRIBUTION: &str =
    "Source: World Bank, World Development Indicators ({LICENCE}). Original source: {SOURCE}.";
/// `terms.toml` attribution template of `dbnomics`.
pub const DBN_ATTRIBUTION: &str =
    "Source: {UPSTREAM_NAME} via DBnomics (CEPREMAP). Terms: {UPSTREAM_TERMS}.";
/// `terms.toml` attribution template of `eurostat`.
pub const ESTAT_ATTRIBUTION: &str = "Source: Eurostat, DOI 10.2908/{DATASET}, accessed {DATE}. Sentinel may have transformed or translated these data; Eurostat is not responsible for this use.";
/// `terms.toml` attribution template of `oecd`.
pub const OECD_ATTRIBUTION: &str = "Source: OECD ({FLOW}), {DATE}.";
/// `terms.toml` attribution template of `bis`.
pub const BIS_ATTRIBUTION: &str = "Source: BIS ({FLOW}).";

/// Restriction ids each provider can emit (equal to `terms.toml` `restrictions`).
pub const WB_RESTRICTIONS: [&str; 0] = [];
/// See [`WB_RESTRICTIONS`].
pub const DBN_RESTRICTIONS: [&str; 1] = ["dbnomics.upstream_terms_unmapped"];
/// See [`WB_RESTRICTIONS`].
pub const ESTAT_RESTRICTIONS: [&str; 2] =
    ["estat.non_eu_geo_noncommercial", "estat.third_party_ecb"];
/// See [`WB_RESTRICTIONS`].
pub const OECD_RESTRICTIONS: [&str; 1] = ["oecd.conf_status_restricted"];
/// See [`WB_RESTRICTIONS`].
pub const BIS_RESTRICTIONS: [&str; 4] = [
    "bis.no_additional_charge",
    "bis.translation_not_official",
    "bis.no_endorsement",
    "bis.pp_national_source_required",
];

/// Eurostat geos whose data may be reused commercially (verified 2026-12-07, Q9): the
/// EU-27, EFTA and candidate countries; plus every code starting `EA`, `EU` or `EFTA`
/// (see [`estat_geo_commercial_ok`]).
pub const ESTAT_COMMERCIAL_OK_GEOS: [&str; 40] = [
    // EU-27
    "AT", "BE", "BG", "CY", "CZ", "DE", "DK", "EE", "EL", "ES", "FI", "FR", "HR", "HU", "IE", "IT",
    "LT", "LU", "LV", "MT", "NL", "PL", "PT", "RO", "SE", "SI", "SK", // EFTA
    "CH", "IS", "LI", "NO", // Candidates
    "AL", "BA", "GE", "MD", "ME", "MK", "RS", "TR", "UA",
];

/// Whether a Eurostat `geo` code may be reused commercially.
#[must_use]
pub fn estat_geo_commercial_ok(geo: &str) -> bool {
    ESTAT_COMMERCIAL_OK_GEOS.contains(&geo)
        || geo.starts_with("EA")
        || geo.starts_with("EU")
        || geo.starts_with("EFTA")
}

/// BIS `CL_SOURCE(1.0)` compiler categories of `COMPILING_ORG` (verified 2026-12-07).
pub const BIS_CL_SOURCE: [(&str, &str); 6] = [
    ("0", "Central bank"),
    ("1", "National Statistical Office"),
    ("2", "Private sector"),
    ("3", "General Government"),
    ("4", "Public corporations"),
    ("5", "IO(Eurostat)"),
];

/// `"<code> <label>"` of a `COMPILING_ORG` code (`"<code> unknown"` otherwise).
#[must_use]
pub fn bis_compiling_org(code: &str) -> String {
    match BIS_CL_SOURCE.iter().find(|(c, _)| *c == code) {
        Some((c, l)) => format!("{c} {l}"),
        None => format!("{code} unknown"),
    }
}

/// BIS property-price flows (national source must be quoted).
pub const BIS_PROPERTY_PRICE_FLOWS: [&str; 3] = ["WS_SPP", "WS_DPP", "WS_CPP"];

/// The fixed pointer to the BIS property-price sources document.
pub const BIS_PP_SOURCES_URL: &str = "https://www.bis.org/pages/statistics/pp-sources.pdf";

/// World Bank licence from the Metadata API `License_Type` (`None` = metadata failed).
#[must_use]
pub fn worldbank_licence(license_type: Option<&str>, source: Option<&str>) -> SeriesLicence {
    let normalized: Option<String> = license_type.map(|t| {
        t.chars()
            .filter(|c| !c.is_whitespace())
            .flat_map(char::to_lowercase)
            .collect()
    });
    let cc_by = matches!(normalized.as_deref(), Some("ccby-4.0" | "ccby4.0"));
    let (licence, export_class) = if cc_by {
        ("CC-BY-4.0".to_owned(), ExportClass::AttributionRequired)
    } else {
        let tail = license_type
            .map(|t| {
                t.chars()
                    .map(|c| {
                        if c.is_ascii_alphanumeric() || c == '.' || c == '-' {
                            c
                        } else {
                            '-'
                        }
                    })
                    .collect::<String>()
            })
            .filter(|t| !t.is_empty())
            .unwrap_or_else(|| "unknown".to_owned());
        (format!("LicenseRef-WB-{tail}"), ExportClass::PersonalUse)
    };
    let attribution = WB_ATTRIBUTION
        .replace("{LICENCE}", license_type.unwrap_or("licence unknown"))
        .replace("{SOURCE}", source.unwrap_or("unknown"));
    SeriesLicence {
        licence,
        export_class,
        share_alike: false,
        attribution,
        restrictions: Vec::new(),
    }
}

/// DBnomics licence: always `PersonalUse`, share-alike, upstream terms unmapped (Q3).
#[must_use]
pub fn dbnomics_licence(upstream_name: &str, upstream_terms: &str) -> SeriesLicence {
    SeriesLicence {
        licence: "LicenseRef-DBnomics-upstream-terms".into(),
        export_class: ExportClass::PersonalUse,
        share_alike: true,
        attribution: DBN_ATTRIBUTION
            .replace("{UPSTREAM_NAME}", upstream_name)
            .replace("{UPSTREAM_TERMS}", upstream_terms),
        restrictions: DBN_RESTRICTIONS.to_vec(),
    }
}

/// Eurostat licence: geo rule and ECB third-party rule (Q4).
#[must_use]
pub fn eurostat_licence(dataset: &str, geo: Option<&str>, date: &str) -> SeriesLicence {
    let mut export_class = ExportClass::AttributionRequired;
    let mut restrictions = Vec::new();
    if geo.is_some_and(|g| !estat_geo_commercial_ok(g)) {
        export_class = export_class.narrow(ExportClass::PersonalUse);
        restrictions.push(ESTAT_RESTRICTIONS[0]);
    }
    if dataset.starts_with("ERT_") || dataset.starts_with("IRT_") {
        export_class = export_class.narrow(ExportClass::PersonalUse);
        restrictions.push(ESTAT_RESTRICTIONS[1]);
    }
    SeriesLicence {
        licence: "CC-BY-4.0".into(),
        export_class,
        share_alike: false,
        attribution: ESTAT_ATTRIBUTION
            .replace("{DATASET}", dataset)
            .replace("{DATE}", date),
        restrictions,
    }
}

/// OECD licence: `CONF_STATUS` other than `F` narrows to `PersonalUse`.
#[must_use]
pub fn oecd_licence(flow: &str, date: &str, conf_restricted: bool) -> SeriesLicence {
    let (export_class, restrictions) = if conf_restricted {
        (ExportClass::PersonalUse, OECD_RESTRICTIONS.to_vec())
    } else {
        (ExportClass::AttributionRequired, Vec::new())
    };
    SeriesLicence {
        licence: "LicenseRef-OECD-TC-Data".into(),
        export_class,
        share_alike: false,
        attribution: OECD_ATTRIBUTION
            .replace("{FLOW}", flow)
            .replace("{DATE}", date),
        restrictions,
    }
}

/// BIS licence (§4.10.4). `ref_area` is the series' `REF_AREA` dimension code.
#[must_use]
pub fn bis_licence(flow: &str, source_ref: Option<&str>, ref_area: &str) -> SeriesLicence {
    let mut attribution = BIS_ATTRIBUTION.replace("{FLOW}", flow);
    if let Some(src) = source_ref.filter(|s| !s.is_empty()) {
        attribution.push_str(&format!(" Original source: {src}."));
    }
    let mut restrictions = BIS_RESTRICTIONS[..3].to_vec();
    let mut export_class = ExportClass::AttributionRequired;
    if BIS_PROPERTY_PRICE_FLOWS.contains(&flow) {
        attribution.push_str(&format!(
            " National source: see {BIS_PP_SOURCES_URL} ({ref_area})."
        ));
        restrictions.push(BIS_RESTRICTIONS[3]);
        export_class = export_class.narrow(ExportClass::PersonalUse);
    }
    SeriesLicence {
        licence: "LicenseRef-BIS-terms-of-permitted-use".into(),
        export_class,
        share_alike: false,
        attribution,
        restrictions,
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]
    use super::*;

    #[test]
    fn wb_license_type_normalization() {
        for t in ["CC BY-4.0", "cc by 4.0", "CC  BY 4.0"] {
            let l = worldbank_licence(Some(t), Some("ILO"));
            assert_eq!(l.licence, "CC-BY-4.0", "{t}");
            assert_eq!(l.export_class, ExportClass::AttributionRequired);
        }
        let l = worldbank_licence(Some("Custom"), None);
        assert_eq!(l.licence, "LicenseRef-WB-Custom");
        assert_eq!(l.export_class, ExportClass::PersonalUse);
        let l = worldbank_licence(None, None);
        assert_eq!(l.licence, "LicenseRef-WB-unknown");
        assert_eq!(l.export_class, ExportClass::PersonalUse);
    }

    #[test]
    fn eurostat_geo_list() {
        assert_eq!(ESTAT_COMMERCIAL_OK_GEOS.len(), 27 + 4 + 9);
        for g in ["DE", "EA", "EA20", "EU27_2020", "EFTA", "NO", "UA"] {
            assert!(estat_geo_commercial_ok(g), "{g}");
        }
        for g in ["US", "JP", "UK", "XK"] {
            assert!(!estat_geo_commercial_ok(g), "{g}");
        }
        let l = eurostat_licence("ERT_BIL_EUR_D", Some("US"), "2026-12-07");
        assert_eq!(l.export_class, ExportClass::PersonalUse);
        assert_eq!(l.restrictions, ESTAT_RESTRICTIONS.to_vec());
    }

    #[test]
    fn bis_compiling_org_table() {
        assert_eq!(bis_compiling_org("3"), "3 General Government");
        assert_eq!(bis_compiling_org("9"), "9 unknown");
    }

    #[test]
    fn narrowing_never_loosens() {
        assert_eq!(
            ExportClass::PersonalUse.narrow(ExportClass::Allowed),
            ExportClass::PersonalUse
        );
    }
}
