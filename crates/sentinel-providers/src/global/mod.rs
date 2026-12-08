//! Global multi-exchange EOD and official regulatory filings connectors (`SPEC-0010`).
//!
//! Plugs into `sentinel-providers` automatically via `build.rs` (`sentinel_has_global`)
//! without modifying `Cargo.toml`, `build.rs`, or `src/lib.rs`.
//!
//! - [`eodhd`]: EODHD global Bulk/EOD + separate splits/dividends (personal BYOK).
//! - [`tiingo`]: Tiingo 30+ year US EOD + IEX live/delayed quotes (personal BYOK).
//! - [`sec_edgar`]: SEC EDGAR Submissions + XBRL CompanyFacts + Form 8-K Exhibit 99.1.
//! - [`cvm`]: CVM Dados Abertos streaming ZIP + Windows-1252 CSV (DFP, ITR, FRE, FCA, IPE).

use sentinel_core::ProviderManifest;

use crate::error::ProviderError;
use crate::manifest::parse_manifest;
use crate::registry::ProviderRegistry;

pub mod cvm;
pub mod eodhd;
pub mod sec_edgar;
pub mod tiingo;
pub mod time;

/// All four bundled `SPEC-0010` `(connector directory, manifest source)` pairs.
pub const GLOBAL_BUNDLED: [(&str, &str); 4] = [
    ("eodhd", eodhd::EODHD_TOML),
    ("tiingo", tiingo::TIINGO_TOML),
    ("sec_edgar", sec_edgar::SEC_EDGAR_TOML),
    ("cvm", cvm::CVM_TOML),
];

/// Parses and validates every bundled `SPEC-0010` global provider manifest.
pub fn bundled_global_manifests() -> Result<Vec<ProviderManifest>, ProviderError> {
    GLOBAL_BUNDLED
        .iter()
        .map(|(_, src)| parse_manifest(src))
        .collect()
}

/// Registers all four `SPEC-0010` global providers into an existing [`ProviderRegistry`].
pub fn register_global_providers(registry: &mut ProviderRegistry) -> Result<(), ProviderError> {
    for manifest in bundled_global_manifests()? {
        registry.register(manifest)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]

    use std::path::Path;

    use super::*;
    use crate::manifest::load_manifest;

    #[test]
    fn all_four_global_manifests_parse_and_match_disk() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("src/global");
        let parsed = bundled_global_manifests().unwrap();
        let ids: Vec<&str> = parsed.iter().map(|m| m.id.as_str()).collect();
        assert_eq!(ids, ["eodhd", "tiingo", "sec_edgar", "cvm_dados_abertos"]);

        for (dir, src) in GLOBAL_BUNDLED {
            let path = root.join(dir).join("provider.toml");
            assert_eq!(load_manifest(&path).unwrap(), parse_manifest(src).unwrap());
        }
    }

    #[test]
    fn commercial_redistribution_and_pit_flags_match_spec_0010() {
        let by = |id: &str| {
            bundled_global_manifests()
                .unwrap()
                .into_iter()
                .find(|m| m.id.as_str() == id)
                .unwrap()
        };

        let eodhd = by("eodhd");
        assert!(
            eodhd.byok_required && !eodhd.pit_vintages && !eodhd.commercial_redistribution_allowed
        );

        let tiingo = by("tiingo");
        assert!(
            tiingo.byok_required
                && !tiingo.pit_vintages
                && !tiingo.commercial_redistribution_allowed
        );

        let sec = by("sec_edgar");
        assert!(!sec.byok_required && sec.pit_vintages && sec.commercial_redistribution_allowed);

        let cvm = by("cvm_dados_abertos");
        assert!(!cvm.byok_required && cvm.pit_vintages && cvm.commercial_redistribution_allowed);
    }

    #[tokio::test(start_paused = true)]
    async fn registers_cleanly_alongside_wave_2_providers() {
        let mut reg = ProviderRegistry::bundled().unwrap();
        register_global_providers(&mut reg).unwrap();
        assert_eq!(reg.len(), 9);
    }
}
