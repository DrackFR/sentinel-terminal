//! Identity (Rule D1, SPEC-0026 §0.5.4).
//!
//! [`HostIdentity`] is the host-internal trait behind both resolvers and the listing
//! check: [`CanonicalPassthroughResolver`] (SPEC-0025 not compiled in) and the SPEC-0025
//! Rosetta resolver (M1-R). Tests inject a fixture through
//! `HostRuntimeBuilder::identity`, which `src/main.rs` never calls.

use std::future::Future;
use std::pin::Pin;

use sentinel_core::shp1::{IdentityLookupDto, IdentityResolutionDto, LookupHintDto};
use sentinel_core::{
    CoreError, EntityNode, EntityResolver, Figi, InstrumentNode, Lei, ProviderId,
    VendorTickerMapping,
};

/// A boxed `Send` future.
pub type BoxFuture<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

/// The host's identity service: answers `identity.resolve` and the listing check.
pub trait HostIdentity: Send + Sync {
    /// Resolves a validated lookup. Never fabricates a FIGI.
    fn resolve<'a>(&'a self, lookup: &'a IdentityLookupDto)
        -> BoxFuture<'a, IdentityResolutionDto>;
}

/// Compile-time fallback when SPEC-0025 is absent (§4.4.2): resolves an already-canonical
/// FIGI and answers `NotFound` for every vendor symbol, so no typed ticker can be fetched.
#[derive(Debug, Clone, Copy, Default)]
pub struct CanonicalPassthroughResolver;

impl HostIdentity for CanonicalPassthroughResolver {
    fn resolve<'a>(
        &'a self,
        lookup: &'a IdentityLookupDto,
    ) -> BoxFuture<'a, IdentityResolutionDto> {
        Box::pin(async move {
            match Figi::parse(&lookup.symbol) {
                Ok(figi) => IdentityResolutionDto::Resolved(Box::new(
                    sentinel_core::shp1::ResolvedIdentityMirrorDto {
                        family: sentinel_core::shp1::FigiFamilyDto {
                            canonical: figi.as_str().to_owned(),
                            exchange_level: None,
                            composite: None,
                            share_class: None,
                        },
                        symbol_display: figi.as_str().to_owned(),
                        exchange: None,
                        asset_class: None,
                        issuer_lei: None,
                        issuer_open_data_id: None,
                        evidence: sentinel_core::shp1::ResolutionEvidenceDto::CanonicalInput,
                        known_at: lookup.as_of.clone(),
                    },
                )),
                Err(_) => IdentityResolutionDto::NotFound,
            }
        })
    }
}

/// Outcome of the listing check (§0.5.4).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ListingCheck {
    /// `Resolved` to exactly the requested canonical FIGI.
    Verified,
    /// `NotFound`, `Ambiguous`, or another FIGI.
    Unverified,
    /// The resolver could not answer.
    Unavailable,
}

/// The listing check of §0.5.4: `(ticker, exchange)` must resolve to `figi`'s family
/// with `figi` as its canonical FIGI.
pub(crate) async fn check_listing(
    identity: &dyn HostIdentity,
    ticker: &str,
    exchange: &str,
    figi: &Figi,
    as_of: &str,
) -> ListingCheck {
    let lookup = IdentityLookupDto {
        symbol: ticker.to_owned(),
        namespace_hint: LookupHintDto::User {
            exchange: Some(exchange.to_owned()),
        },
        asset_class: None,
        as_of: as_of.to_owned(),
    };
    match identity.resolve(&lookup).await {
        IdentityResolutionDto::Resolved(resolved) if resolved.family.canonical == figi.as_str() => {
            ListingCheck::Verified
        }
        IdentityResolutionDto::Unavailable { .. } => ListingCheck::Unavailable,
        IdentityResolutionDto::Resolved(_)
        | IdentityResolutionDto::Ambiguous { .. }
        | IdentityResolutionDto::NotFound => ListingCheck::Unverified,
    }
}

/// The resolver handed to a connector for one job: it knows exactly the listing the
/// host verified before the fetch (`provider`, vendor symbol → requested FIGI) and
/// nothing else, so the connector's own D1 check (`transform_data` / `parse_*`) fails
/// with `ProviderError::Unresolved` for any other symbol in the vendor answer.
#[derive(Debug, Clone)]
pub(crate) struct JobResolver {
    pub(crate) provider: ProviderId,
    pub(crate) symbol: String,
    pub(crate) figi: Figi,
}

impl EntityResolver for JobResolver {
    fn resolve_vendor_ticker(
        &self,
        provider: &ProviderId,
        vendor_symbol: &str,
    ) -> Result<Option<VendorTickerMapping>, CoreError> {
        if provider == &self.provider && vendor_symbol.eq_ignore_ascii_case(&self.symbol) {
            Ok(Some(VendorTickerMapping::deterministic(
                provider.clone(),
                vendor_symbol,
                self.figi.clone(),
            )))
        } else {
            Ok(None)
        }
    }

    fn instrument(&self, _figi: &Figi) -> Result<Option<InstrumentNode>, CoreError> {
        Ok(None)
    }

    fn entity_by_lei(&self, _lei: &Lei) -> Result<Option<EntityNode>, CoreError> {
        Ok(None)
    }
}
