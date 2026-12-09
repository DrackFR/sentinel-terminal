//! # sentinel-providers
//!
//! External data connectors (TET trait), centralized GCRA / token-bucket rate
//! limiting and WebSocket lifecycle management. Depends only on `sentinel-core`
//! and is never imported by `apps/desktop` (Rule S1).
//!
//! `SPEC-0004` (Wave 2) provides:
//!
//! - [`rate_limit`]: four deterministic strategies behind one [`RateLimiter`].
//! - [`http`]: shared HTTP/2 gateway, redacted BYOK [`SecretString`] (Rule S5).
//! - [`manifest`] and [`registry`]: `provider.toml` loading and provider catalog.
//! - [`official`]: B3 COTAHIST, BCB SGS/Olinda, IBGE SIDRA, FRED/ALFRED.
//! - [`brapi`]: Brapi Pro (raw OHLCV separated from corporate actions).
//!
//! # Conditional Wave 3 / 4 modules
//!
//! `build.rs` sets `sentinel_has_stream` / `sentinel_has_global` when
//! `src/stream/mod.rs` / `src/global/mod.rs` exist, so SPEC-0007 and SPEC-0010 plug
//! in without touching this file or `Cargo.toml`.

pub mod brapi;
pub mod error;
pub mod http;
pub mod manifest;
pub mod official;
pub mod policy;
pub mod rate_limit;
pub mod registry;
pub mod vintage;

#[cfg(sentinel_has_global)]
pub mod global;
#[cfg(sentinel_has_stream)]
pub mod stream;

pub use error::ProviderError;
pub use http::{HttpGateway, SecretString};
pub use policy::{FetchMode, OptInGrant};
pub use rate_limit::RateLimiter;
pub use registry::ProviderRegistry;
pub use vintage::{fold_capture, KnownAtBasis, SegmentDelta, VintageSegment};

/// Stable identifier of this layer.
pub const CRATE_ID: &str = "sentinel-providers";

/// Name of the upstream layer this crate builds on (compile-time proof of the S1 edge).
pub const UPSTREAM: &str = sentinel_core::CRATE_ID;

#[cfg(test)]
mod tests {
    #[test]
    fn depends_only_on_core() {
        assert_eq!(super::UPSTREAM, "sentinel-core");
    }
}
