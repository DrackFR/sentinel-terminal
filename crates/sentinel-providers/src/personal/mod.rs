//! Personal-use unofficial data connectors (owner decision 2026-12-09; audit P-65).
//!
//! Every connector in this tree:
//! - declares `use_class = "personal_use"` and `commercial_redistribution_allowed = false`
//!   in its `provider.toml`, and `tos_class = "personal_use"`, `fetch_mode = "opt_in_download"`,
//!   `default_enabled = false` in `policy/providers.toml`;
//! - stays **off by default** behind the single `personal_use` setting (zero network calls
//!   when off, enforced both by host routing and by [`crate::policy::FetchGate`]);
//! - is clearly labelled in the UI wherever its data appears;
//! - is never registered or enabled when compiled with `--features distributed`.

use sentinel_core::ProviderManifest;

use crate::error::ProviderError;
use crate::manifest::parse_manifest;
use crate::registry::ProviderRegistry;

pub mod nasdaq;
pub mod tradingview;
pub mod yahoo;
pub mod youtube;

/// All bundled personal-use `(connector directory, manifest source)` pairs.
pub const PERSONAL_BUNDLED: [(&str, &str); 4] = [
    ("yahoo", yahoo::YAHOO_TOML),
    ("tradingview", tradingview::TRADINGVIEW_TOML),
    ("nasdaq", nasdaq::NASDAQ_TOML),
    ("youtube", youtube::YOUTUBE_TOML),
];

/// Parses and validates every bundled personal-use provider manifest.
pub fn bundled_personal_manifests() -> Result<Vec<ProviderManifest>, ProviderError> {
    PERSONAL_BUNDLED
        .iter()
        .map(|(_, src)| parse_manifest(src))
        .collect()
}

/// `false` in a distributed build: personal-use sources can never be enabled there.
pub const PERSONAL_USE_ALLOWED: bool = !cfg!(feature = "distributed");

/// `false` in a `--features distributed` build, where no personal-use source may run.
#[must_use]
pub const fn personal_use_allowed() -> bool {
    !cfg!(feature = "distributed")
}

/// Registers all personal-use providers into `registry`.
///
/// In a `--features distributed` build this is a no-op (personal-use sources are never
/// registered in distributed binaries).
pub fn register_personal_providers(registry: &mut ProviderRegistry) -> Result<(), ProviderError> {
    if cfg!(feature = "distributed") {
        return Ok(());
    }
    for manifest in bundled_personal_manifests()? {
        registry.register(manifest)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]
    use std::path::Path;

    use sentinel_core::UseClass;

    use super::*;
    use crate::manifest::load_manifest;
    use crate::policy::FetchMode;

    #[test]
    fn personal_manifests_parse_and_match_disk() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("src/personal");
        let parsed = bundled_personal_manifests().unwrap();
        let ids: Vec<&str> = parsed.iter().map(|m| m.id.as_str()).collect();
        assert_eq!(ids, ["yahoo", "tradingview", "nasdaq", "youtube"]);
        for m in &parsed {
            assert_eq!(m.use_class, UseClass::PersonalUse);
            assert!(!m.commercial_redistribution_allowed);
            assert!(!m.byok_required);
        }
        for (dir, src) in PERSONAL_BUNDLED {
            let path = root.join(dir).join("provider.toml");
            assert_eq!(load_manifest(&path).unwrap(), parse_manifest(src).unwrap());
        }
    }

    #[tokio::test(start_paused = true)]
    async fn yahoo_registers_as_opt_in_download_off_by_default() {
        let mut reg = ProviderRegistry::bundled().unwrap();
        register_personal_providers(&mut reg).unwrap();
        let id = sentinel_core::ProviderId::new("yahoo").unwrap();
        assert_eq!(reg.fetch_mode(&id), Some(FetchMode::OptInDownload));
        let tv = sentinel_core::ProviderId::new("tradingview").unwrap();
        assert_eq!(reg.fetch_mode(&tv), Some(FetchMode::OptInDownload));
    }
}
