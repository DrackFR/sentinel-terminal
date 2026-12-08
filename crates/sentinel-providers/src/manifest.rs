//! Declarative `provider.toml` loader / validator (SPEC-0004 section 4.3).
//!
//! Validation is delegated to [`sentinel_core::ProviderManifest`] (strict, unknown
//! keys rejected). The five Wave 2 manifests are embedded with `include_str!` so the
//! binary never depends on the source tree at runtime.

use std::path::Path;

use sentinel_core::ProviderManifest;

use crate::error::ProviderError;

/// `b3_cotahist` manifest source.
pub const B3_COTAHIST_TOML: &str = include_str!("official/b3_cotahist/provider.toml");
/// `bcb` manifest source.
pub const BCB_TOML: &str = include_str!("official/bcb/provider.toml");
/// `ibge` manifest source.
pub const IBGE_TOML: &str = include_str!("official/ibge/provider.toml");
/// `fred_alfred` manifest source.
pub const FRED_ALFRED_TOML: &str = include_str!("official/fred_alfred/provider.toml");
/// `brapi` manifest source.
pub const BRAPI_TOML: &str = include_str!("brapi/provider.toml");

/// All bundled `(connector directory, manifest source)` pairs.
pub const BUNDLED: [(&str, &str); 5] = [
    ("b3_cotahist", B3_COTAHIST_TOML),
    ("bcb", BCB_TOML),
    ("ibge", IBGE_TOML),
    ("fred_alfred", FRED_ALFRED_TOML),
    ("brapi", BRAPI_TOML),
];

/// Parses and validates a manifest document.
pub fn parse_manifest(input: &str) -> Result<ProviderManifest, ProviderError> {
    ProviderManifest::from_toml_str(input).map_err(|e| ProviderError::Manifest(e.to_string()))
}

/// Reads, parses and validates a `provider.toml` from disk.
pub fn load_manifest(path: &Path) -> Result<ProviderManifest, ProviderError> {
    let text = std::fs::read_to_string(path)
        .map_err(|e| ProviderError::Manifest(format!("{}: {e}", path.display())))?;
    parse_manifest(&text)
}

/// Parses every bundled manifest.
pub fn bundled_manifests() -> Result<Vec<ProviderManifest>, ProviderError> {
    BUNDLED.iter().map(|(_, src)| parse_manifest(src)).collect()
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]
    use super::*;
    use sentinel_core::{Protocol, RateLimitKind};

    #[test]
    fn all_five_bundled_manifests_parse() {
        let all = bundled_manifests().unwrap();
        let ids: Vec<&str> = all.iter().map(|m| m.id.as_str()).collect();
        assert_eq!(ids, ["b3_cotahist", "bcb", "ibge", "fred_alfred", "brapi"]);
    }

    #[test]
    fn manifest_files_exist_on_disk_and_match_bundle() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
        for (dir, src) in BUNDLED {
            let rel = if dir == "brapi" {
                root.join("brapi/provider.toml")
            } else {
                root.join("official").join(dir).join("provider.toml")
            };
            assert_eq!(load_manifest(&rel).unwrap(), parse_manifest(src).unwrap());
        }
    }

    #[test]
    fn declared_flags_follow_the_spec() {
        let by = |id: &str| {
            bundled_manifests()
                .unwrap()
                .into_iter()
                .find(|m| m.id.as_str() == id)
                .unwrap()
        };
        let b3 = by("b3_cotahist");
        assert_eq!(b3.protocols, [Protocol::PositionalFile]);
        assert!(!b3.pit_vintages && !b3.byok_required && b3.commercial_redistribution_allowed);
        let fred = by("fred_alfred");
        assert!(fred.pit_vintages && fred.byok_required);
        assert_eq!(fred.rate_limit.kind, RateLimitKind::FixedWindow);
        assert_eq!(
            (fred.rate_limit.requests, fred.rate_limit.per_seconds),
            (120, 60)
        );
        assert!(by("bcb").pit_vintages && !by("bcb").byok_required);
        assert!(by("ibge").pit_vintages);
        let brapi = by("brapi");
        assert!(brapi.byok_required && !brapi.pit_vintages);
    }

    #[test]
    fn unknown_keys_and_bad_values_are_rejected() {
        assert!(parse_manifest("id = \"x\"\nbogus = 1").is_err());
        let broken = BCB_TOML.replace("per_seconds = 1", "per_seconds = 0");
        assert!(parse_manifest(&broken).is_err());
    }
}
