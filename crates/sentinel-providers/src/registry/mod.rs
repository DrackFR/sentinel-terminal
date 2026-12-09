//! Provider registry: validated manifests plus, per provider, one shared
//! [`RateLimiter`], one [`CircuitBreaker`] (SPEC-0028 §4.2.2) and the fetch mode of
//! its policy row (§4.3.5).

use std::collections::{BTreeMap, HashMap};
use std::fmt;
use std::sync::{Arc, Mutex, PoisonError};

use sentinel_core::{AssetClass, ProviderId, ProviderManifest, UseClass};

use crate::error::ProviderError;
use crate::http::breaker::{BreakerSnapshot, CircuitBreaker};
use crate::http::{HttpGateway, HttpTransport, SecretString, REDACTED};
use crate::manifest::bundled_manifests;
use crate::policy::limits::{windows_for, CredentialState};
use crate::policy::{policy, FetchGate, FetchMode, GrantTable, OptInGrant};
use crate::rate_limit::RateLimiter;

#[derive(Debug)]
struct Entry {
    manifest: ProviderManifest,
    limiter: RateLimiter,
    breaker: Arc<CircuitBreaker>,
    fetch_mode: FetchMode,
}

/// Limiter of the current credential of one provider (§4.2.7).
struct CredentialLimiter {
    state: CredentialState,
    /// SHA-256 of the credential: an identity, never printed (Rule S5).
    fingerprint: Option<[u8; 32]>,
    limiter: RateLimiter,
}

impl fmt::Debug for CredentialLimiter {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let fingerprint: &dyn fmt::Debug = if self.fingerprint.is_some() {
            &REDACTED
        } else {
            &None::<()>
        };
        f.debug_struct("CredentialLimiter")
            .field("state", &self.state)
            .field("fingerprint", fingerprint)
            .field("limiter", &self.limiter)
            .finish()
    }
}

/// Catalog of registered providers. Cloning limiters shares their state, so every
/// connector of the same provider contends on the same budget.
#[derive(Debug, Default)]
pub struct ProviderRegistry {
    entries: BTreeMap<ProviderId, Entry>,
    grants: GrantTable,
    credential_limiters: Mutex<HashMap<ProviderId, CredentialLimiter>>,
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
    ///
    /// The id must have a row in the policy file (`Policy` otherwise), and a provider
    /// whose `fetch_mode` is `prohibited` cannot be registered (§4.3.5).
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
        let row = policy()?.row(manifest.id.as_str()).ok_or_else(|| {
            ProviderError::Policy(format!(
                "provider `{}` has no row in providers.toml",
                manifest.id
            ))
        })?;
        if row.fetch_mode == FetchMode::Prohibited {
            return Err(ProviderError::Policy(format!(
                "provider `{}` has fetch_mode = prohibited and cannot be registered",
                manifest.id
            )));
        }
        if cfg!(feature = "distributed") && manifest.use_class == UseClass::PersonalUse {
            return Err(ProviderError::Policy(format!(
                "provider `{}` is personal_use and cannot be registered in a distributed build",
                manifest.id
            )));
        }
        let limiter = RateLimiter::from_profile(&manifest.rate_limit)?;
        self.entries.insert(
            manifest.id.clone(),
            Entry {
                manifest,
                limiter,
                breaker: Arc::new(CircuitBreaker::new()),
                fetch_mode: row.fetch_mode,
            },
        );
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
        self.entries.get(id).map(|e| &e.manifest)
    }

    /// Shared limiter of a provider.
    #[must_use]
    pub fn limiter(&self, id: &ProviderId) -> Option<RateLimiter> {
        self.entries.get(id).map(|e| e.limiter.clone())
    }

    /// Shared circuit breaker of a provider.
    #[must_use]
    pub fn breaker(&self, id: &ProviderId) -> Option<Arc<CircuitBreaker>> {
        self.entries.get(id).map(|e| Arc::clone(&e.breaker))
    }

    /// Breaker health of a provider (SPEC-0026 X-26).
    #[must_use]
    pub fn health(&self, id: &ProviderId) -> Option<BreakerSnapshot> {
        self.entries.get(id).map(|e| e.breaker.snapshot())
    }

    /// Fetch mode of a registered provider.
    #[must_use]
    pub fn fetch_mode(&self, id: &ProviderId) -> Option<FetchMode> {
        self.entries.get(id).map(|e| e.fetch_mode)
    }

    /// Records a user's opt-in (constructed by the host after explicit confirmation).
    /// Grants live in memory only; persisting them belongs to the host.
    pub fn grant_opt_in(&self, grant: OptInGrant) {
        self.grants
            .write()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(grant.provider.clone(), grant);
    }

    /// Withdraws a user's opt-in.
    pub fn revoke_opt_in(&self, provider: &ProviderId) {
        self.grants
            .write()
            .unwrap_or_else(PoisonError::into_inner)
            .remove(provider);
    }

    /// Grants opt-in for every registered `personal_use` provider (single setting).
    /// No-op when compiled with the `distributed` feature.
    pub fn grant_personal_use(&self, granted_at: jiff::Timestamp) {
        if cfg!(feature = "distributed") {
            return;
        }
        let ids: Vec<ProviderId> = self
            .entries
            .values()
            .filter(|e| e.manifest.use_class == UseClass::PersonalUse)
            .map(|e| e.manifest.id.clone())
            .collect();
        let mut grants = self.grants.write().unwrap_or_else(PoisonError::into_inner);
        for provider in ids {
            grants.insert(
                provider.clone(),
                OptInGrant {
                    provider,
                    granted_at,
                },
            );
        }
    }

    /// Revokes opt-in for every registered `personal_use` provider (single setting).
    pub fn revoke_personal_use(&self) {
        let ids: Vec<ProviderId> = self
            .entries
            .values()
            .filter(|e| e.manifest.use_class == UseClass::PersonalUse)
            .map(|e| e.manifest.id.clone())
            .collect();
        let mut grants = self.grants.write().unwrap_or_else(PoisonError::into_inner);
        for provider in ids {
            grants.remove(&provider);
        }
    }

    /// A gateway for `id` over `transport`, sharing the provider's limiter and breaker,
    /// with single-flight on, and checking its fetch mode before any transport call.
    pub fn gateway(
        &self,
        id: &ProviderId,
        transport: Arc<dyn HttpTransport>,
    ) -> Result<HttpGateway, ProviderError> {
        let entry = self
            .entries
            .get(id)
            .ok_or_else(|| ProviderError::Policy(format!("provider `{id}` is not registered")))?;
        Ok(
            HttpGateway::with_transport(transport, entry.limiter.clone())
                .with_single_flight()
                .with_breaker(Arc::clone(&entry.breaker))
                .with_fetch_gate(FetchGate::new(
                    id.clone(),
                    entry.fetch_mode,
                    Arc::clone(&self.grants),
                )),
        )
    }

    /// The limiter of the provider's current credential (§4.2.7): the manifest window
    /// plus the policy rows matching `state`. Each distinct credential fingerprint gets
    /// its own limiter; a changed key (or state) replaces, and drops, the old one.
    pub fn limiter_for_credential(
        &self,
        id: &ProviderId,
        state: CredentialState,
        credential: Option<&SecretString>,
    ) -> Result<RateLimiter, ProviderError> {
        let entry = self
            .entries
            .get(id)
            .ok_or_else(|| ProviderError::Policy(format!("provider `{id}` is not registered")))?;
        let fingerprint = credential.map(SecretString::fingerprint);
        let mut map = self
            .credential_limiters
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        if let Some(current) = map.get(id) {
            if current.state == state && current.fingerprint == fingerprint {
                return Ok(current.limiter.clone());
            }
        }
        let row = policy()?.row(id.as_str()).ok_or_else(|| {
            ProviderError::Policy(format!("provider `{id}` has no row in providers.toml"))
        })?;
        let windows = windows_for(row, state)?;
        let limiter = RateLimiter::from_profile_with_windows(&entry.manifest.rate_limit, &windows)?;
        map.insert(
            id.clone(),
            CredentialLimiter {
                state,
                fingerprint,
                limiter: limiter.clone(),
            },
        );
        Ok(limiter)
    }

    /// All manifests, ordered by id.
    pub fn manifests(&self) -> impl Iterator<Item = &ProviderManifest> {
        self.entries.values().map(|e| &e.manifest)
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
        // Manifest burst is 1: the first call passes, then 120/min => 500 ms spacing.
        assert_eq!(l.reserve(1).unwrap(), std::time::Duration::ZERO);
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
