//! Object-safe remote identity resolution port (SPEC-0025 §4.1.11).
//!
//! Implemented host-side by `RosettaService` and desktop-side by the host bridge
//! (SPEC-0006 Amendment A4), keeping `apps/desktop` free of `sentinel-providers` (Rule S1).

use std::future::Future;
use std::pin::Pin;

use crate::rosetta::lookup::{IdentityLookup, IdentityResolution};

/// Boxed `Send` future returned by [`IdentityResolutionPort::resolve`].
pub type IdentityFuture<'a> = Pin<Box<dyn Future<Output = IdentityResolution> + Send + 'a>>;

/// Object-safe async port for remote entity resolution.
pub trait IdentityResolutionPort: Send + Sync {
    /// Resolves `lookup` asynchronously against the host Rosetta service.
    fn resolve<'a>(&'a self, lookup: &'a IdentityLookup) -> IdentityFuture<'a>;
}
