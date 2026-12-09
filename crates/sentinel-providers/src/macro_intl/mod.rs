//! International and SDMX macro providers (SPEC-0033): World Bank (WDI), DBnomics,
//! Eurostat, OECD and BIS, the shared SDMX layer and the global series address layer
//! (`PREFIX:CODE`: `WB:`, `DBN:`, `ESTAT:`, `OECD:`, `BIS:`).
//!
//! Every emitted `MacroObservation` carries a period-start `observation_date`, a
//! `known_at` never earlier than publication (D3), a collision-free `vintage_id`, raw
//! source flags and a per-series licence (S6). All five sources are keyless; every
//! request uses `Auth::None`. The gateway and the clock are always injected by the
//! host (§4.12).
//!
//! Canonical ids: `wb:<IND>/<AREA>`, `dbn:<PROVIDER>/<DATASET>/<SERIES>`,
//! `estat:<DATASET>/<KEY>`, `oecd:<AGENCY>/<FLOW>/<KEY>`, `bis:<WS_FLOW>/<KEY>`.

pub mod address;
pub mod bis;
pub mod dbnomics;
pub mod error;
pub mod eurostat;
pub mod licence;
pub mod model;
pub mod oecd;
pub mod period;
pub mod pit;
pub mod sdmx;
pub mod source;
pub mod worldbank;

#[cfg(test)]
mod perf;
#[cfg(test)]
mod scan_tests;
#[cfg(test)]
mod test_support;

use sentinel_core::ProviderManifest;

pub use address::{
    scan_refs, AddressTarget, DbnReleasePin, GlobalAddress, GlobalSeriesResolver, NamespacedPrefix,
    PrefixHandler, WbAreaTable, MAX_REFS_PER_EXPRESSION, REGISTRABLE_PREFIXES,
};
pub use bis::BisProvider;
pub use dbnomics::DbnomicsProvider;
pub use error::{AddressError, MacroIntlError};
pub use eurostat::EurostatProvider;
pub use licence::{ExportClass, SeriesLicence};
pub use model::{
    CaptureDiagnostics, FreshnessHint, IntlObservation, KnownAtBasis, ObsFlags, ObsWindow,
    SeriesCapture, SeriesMeta, SourceStamp,
};
pub use oecd::OecdProvider;
pub use period::{parse_period, Frequency};
pub use pit::PriorRow;
pub use source::{MacroIntlProvider, MacroIntlQuery, MacroIntlSource, MAX_BODY_BYTES};
pub use worldbank::WorldBankProvider;

use crate::registry::ProviderRegistry;

/// `(id, provider.toml source)` of the five connectors.
pub const MACRO_INTL_BUNDLED: [(&str, &str); 5] = [
    ("worldbank", worldbank::PROVIDER_TOML),
    ("dbnomics", dbnomics::PROVIDER_TOML),
    ("eurostat", eurostat::PROVIDER_TOML),
    ("oecd", oecd::PROVIDER_TOML),
    ("bis", bis::PROVIDER_TOML),
];

/// Parses the five manifests.
pub fn macro_intl_manifests() -> Result<Vec<ProviderManifest>, MacroIntlError> {
    MACRO_INTL_BUNDLED
        .iter()
        .map(|(_, src)| ProviderManifest::from_toml_str(src).map_err(MacroIntlError::from))
        .collect()
}

/// Registers the five manifests (the protected `manifest::BUNDLED` is never edited).
pub fn register_macro_intl_providers(reg: &mut ProviderRegistry) -> Result<(), MacroIntlError> {
    for manifest in macro_intl_manifests()? {
        reg.register(manifest).map_err(MacroIntlError::Provider)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]

    use sentinel_core::{Protocol, RateLimitKind};
    use serde::Deserialize;

    use super::*;
    use crate::policy::{policy, ExportClass as PolicyExport};

    /// The `terms.toml` schema (§4.11), closed.
    #[derive(Debug, Deserialize)]
    #[serde(deny_unknown_fields)]
    struct Terms {
        provider: String,
        licence: String,
        export_class: PolicyExport,
        share_alike: bool,
        attribution: String,
        restrictions: Vec<String>,
        terms_url: String,
        docs: Vec<String>,
        accessed: toml::value::Datetime,
    }

    const TERMS: [(&str, &str); 5] = [
        ("worldbank", include_str!("worldbank/terms.toml")),
        ("dbnomics", include_str!("dbnomics/terms.toml")),
        ("eurostat", include_str!("eurostat/terms.toml")),
        ("oecd", include_str!("oecd/terms.toml")),
        ("bis", include_str!("bis/terms.toml")),
    ];

    #[test]
    fn five_manifests_match_the_spec_table() {
        let manifests = macro_intl_manifests().unwrap();
        let ids: Vec<&str> = manifests.iter().map(|m| m.id.as_str()).collect();
        assert_eq!(ids, ["worldbank", "dbnomics", "eurostat", "oecd", "bis"]);
        let table = [
            (
                "Global",
                vec![Protocol::Rest],
                true,
                RateLimitKind::TokenBucket,
                60,
                60,
                4,
            ),
            (
                "Global",
                vec![Protocol::Rest],
                false,
                RateLimitKind::TokenBucket,
                30,
                60,
                2,
            ),
            (
                "EU",
                vec![Protocol::Rest, Protocol::Sdmx],
                true,
                RateLimitKind::SequentialBurstOne,
                1,
                2,
                1,
            ),
            (
                "Global",
                vec![Protocol::Rest, Protocol::Sdmx],
                true,
                RateLimitKind::TokenBucket,
                48,
                3600,
                8,
            ),
            (
                "Global",
                vec![Protocol::Rest, Protocol::Sdmx],
                false,
                RateLimitKind::TokenBucket,
                30,
                60,
                2,
            ),
        ];
        for (m, (region, protocols, commercial, kind, requests, per, burst)) in
            manifests.iter().zip(table)
        {
            let id = m.id.as_str();
            assert_eq!(m.region, region, "{id}");
            assert_eq!(m.protocols, protocols, "{id}");
            assert_eq!(m.commercial_redistribution_allowed, commercial, "{id}");
            assert!(m.pit_vintages && !m.byok_required, "{id}");
            assert_eq!(m.asset_classes.len(), 1, "{id}");
            assert_eq!(
                m.contract_tests,
                vec![format!("src/macro_intl/{id}/contract_tests.rs")]
            );
            assert_eq!(m.rate_limit.kind, kind, "{id}");
            assert_eq!(m.rate_limit.requests, requests, "{id}");
            assert_eq!(m.rate_limit.per_seconds, per, "{id}");
            assert_eq!(m.rate_limit.burst, Some(burst), "{id}");
        }
    }

    #[test]
    fn registration_into_an_empty_registry() {
        let mut reg = ProviderRegistry::new();
        register_macro_intl_providers(&mut reg).unwrap();
        assert_eq!(reg.len(), 5);
        for (id, _) in MACRO_INTL_BUNDLED {
            let pid = sentinel_core::ProviderId::new(id).unwrap();
            assert!(reg.manifest(&pid).is_some(), "{id}");
            assert!(reg.limiter(&pid).is_some(), "{id}");
        }
        // A second registration is a duplicate.
        assert!(register_macro_intl_providers(&mut reg).is_err());
    }

    #[test]
    fn terms_files_parse_and_agree_with_policy_and_manifest() {
        let manifests = macro_intl_manifests().unwrap();
        let attribution = [
            licence::WB_ATTRIBUTION,
            licence::DBN_ATTRIBUTION,
            licence::ESTAT_ATTRIBUTION,
            licence::OECD_ATTRIBUTION,
            licence::BIS_ATTRIBUTION,
        ];
        let restrictions: [&[&str]; 5] = [
            &licence::WB_RESTRICTIONS,
            &licence::DBN_RESTRICTIONS,
            &licence::ESTAT_RESTRICTIONS,
            &licence::OECD_RESTRICTIONS,
            &licence::BIS_RESTRICTIONS,
        ];
        for (i, (id, src)) in TERMS.iter().enumerate() {
            let terms: Terms = toml::from_str(src).unwrap();
            assert_eq!(terms.provider, *id);
            assert_eq!(terms.accessed.to_string(), "2026-12-07", "{id}");
            assert!(!terms.docs.is_empty(), "{id}");
            assert!(terms.docs.iter().all(|d| d.starts_with("https://")), "{id}");
            assert_eq!(terms.attribution, attribution[i], "{id}");
            assert_eq!(terms.restrictions, restrictions[i], "{id}");

            // PF-4 row.
            let row = policy().unwrap().row(id).unwrap();
            assert_eq!(terms.licence, row.licence, "{id}");
            assert_eq!(terms.export_class, row.export_class, "{id}");
            assert_eq!(terms.share_alike, row.share_alike, "{id}");
            assert_eq!(terms.terms_url, row.terms_url, "{id}");

            // SPEC-0028 gate rule 3, and never looser than the manifest.
            let m = &manifests[i];
            let personal = matches!(
                terms.export_class,
                PolicyExport::PersonalUse | PolicyExport::Forbidden
            );
            assert!(!(m.commercial_redistribution_allowed && personal), "{id}");
            assert!(
                m.commercial_redistribution_allowed || terms.export_class != PolicyExport::Allowed,
                "{id}"
            );
        }
        // Unknown fields are rejected.
        let extra = format!("{}\nextra = 1\n", TERMS[0].1);
        assert!(toml::from_str::<Terms>(&extra).is_err());
    }
}
