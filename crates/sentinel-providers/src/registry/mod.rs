//! Provider registry: validated manifests plus one shared [`RateLimiter`] per provider.

use std::collections::BTreeMap;

use sentinel_core::{AssetClass, ProviderId, ProviderManifest};

use crate::error::ProviderError;
use crate::manifest::bundled_manifests;
use crate::rate_limit::RateLimiter;

/// Catalog of registered providers. Cloning limiters shares their state, so every
/// connector of the same provider contends on the same budget.
#[derive(Debug, Default)]
pub struct ProviderRegistry {
    entries: BTreeMap<ProviderId, (ProviderManifest, RateLimiter)>,
}

impl ProviderRegistry {
    /// Empty registry.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Registry preloaded with the five Wave 2 manifests.
    pub fn bundled() -> Result<Self, ProviderError> {
        let mut reg = Self::new();
        for manifest in bundled_manifests()? {
            reg.register(manifest)?;
        }
        Ok(reg)
    }

    /// Validates and registers a manifest; duplicate ids are rejected.
    pub fn register(&mut self, manifest: ProviderManifest) -> Result<(), ProviderError> {
        manifest
            .validate()
            .map_err(|e| ProviderError::Manifest(e.to_string()))?;
        if self.entries.contains_key(&manifest.id) {
            return Err(ProviderError::Manifest(format!(
                "duplicate provider id `{}`",
                manifest.id
            )));
        }
        let limiter = RateLimiter::from_profile(&manifest.rate_limit)?;
        self.entries.insert(manifest.id.clone(), (manifest, limiter));
        Ok(())
    }

    /// Number of registered providers.
    #[must_use]
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    /// Whether no provider is registered.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// Manifest of a provider.
    #[must_use]
    pub fn manifest(&self, id: &ProviderId) -> Option<&ProviderManifest> {
        self.entries.get(id).map(|(m, _)| m)
    }

    /// Shared limiter of a provider.
    #[must_use]
    pub fn limiter(&self, id: &ProviderId) -> Option<RateLimiter> {
        self.entries.get(id).map(|(_, l)| l.clone())
    }

    /// All manifests, ordered by id.
    pub fn manifests(&self) -> impl Iterator<Item = &ProviderManifest> {
        self.entries.values().map(|(m, _)| m)
    }

    /// Providers covering a region (e.g. `BR`).
    pub fn by_region<'a>(&'a self, region: &'a str) -> impl Iterator<Item = &'a ProviderManifest> {
        self.manifests().filter(move |m| m.region == region)
    }

    /// Providers covering an asset class.
    pub fn by_asset_class(&self, class: AssetClass) -> impl Iterator<Item = &ProviderManifest> {
        self.manifests()
            .filter(move |m| m.asset_classes.contains(&class))
    }

    /// Providers that need a BYOK credential.
    pub fn byok(&self) -> impl Iterator<Item = &ProviderManifest> {
        self.manifests().filter(|m| m.byok_required)
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]
    use super::*;

    #[tokio::test(start_paused = true)]
    async fn bundled_registry_indexes_five_providers() {
        let reg = ProviderRegistry::bundled().unwrap();
        assert_eq!(reg.len(), 5);
        assert_eq!(reg.by_region("BR").count(), 4);
        assert_eq!(reg.by_region("US").count(), 1);
        let byok: Vec<&str> = reg.byok().map(|m| m.id.as_str()).collect();
        assert_eq!(byok, ["brapi", "fred_alfred"]);
        assert!(reg.by_asset_class(AssetClass::Mac).count() >= 3);
        let fred = ProviderId::new("fred_alfred").unwrap();
        let l = reg.limiter(&fred).unwrap();
        // Manifest burst is 10: ten calls pass, then 120/min => 500 ms spacing.
        for _ in 0..10 {
            assert_eq!(l.reserve(1).unwrap(), std::time::Duration::ZERO);
        }
        // Same underlying state for every handle.
        assert_eq!(
            reg.limiter(&fred).unwrap().reserve(1).unwrap(),
            std::time::Duration::from_millis(500)
        );
    }

    #[tokio::test(start_paused = true)]
    async fn duplicate_ids_are_rejected() {
        let mut reg = ProviderRegistry::bundled().unwrap();
        let dup = reg.manifests().next().unwrap().clone();
        assert!(reg.register(dup).is_err());
    }
}
