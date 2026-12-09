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
