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
//!
//! `build.rs` also sets `sentinel_has_macro_intl`, `sentinel_has_macro_us` and
//! `sentinel_has_prediction` when the matching `src/<module>/mod.rs` exists
//! (Architect pre-flight, SPEC-0028 Amendment A4):
//!
//! - `macro_intl` (SPEC-0033): World Bank, DBnomics, Eurostat, OECD and BIS macro series.
//! - `macro_us` (SPEC-0034): BLS, BEA, EIA, FiscalData, CFTC COT.
//! - `prediction` (SPEC-0036): keyless Kalshi/Polymarket REST metadata.
//! - `rosetta` (SPEC-0025, `sentinel_has_rosetta`): OpenFIGI, GLEIF LEI, OpenData (fixture) and OpenSanctions entity resolution.
//!
//! Each of these three declarations also carries a never-true
//! `#[cfg_attr(any(), path = "fmt_placeholder.rs")]`. rustc never applies it. rustfmt
//! resolves every `mod` regardless of `cfg` and falls back to that path only while the
//! real `mod.rs` is absent, so `cargo fmt --check` passes before the tree lands and
//! still checks the tree once it exists.

pub mod brapi;
pub mod error;
pub mod http;
pub mod manifest;
pub mod news;
pub mod official;
pub mod personal;
pub mod policy;
pub mod rate_limit;
pub mod registry;
pub mod vintage;

#[cfg(sentinel_has_global)]
pub mod global;
#[cfg(sentinel_has_macro_intl)]
#[cfg_attr(any(), path = "fmt_placeholder.rs")]
pub mod macro_intl;
#[cfg(sentinel_has_macro_us)]
#[cfg_attr(any(), path = "fmt_placeholder.rs")]
pub mod macro_us;
#[cfg(sentinel_has_prediction)]
#[cfg_attr(any(), path = "fmt_placeholder.rs")]
pub mod prediction;
#[cfg(sentinel_has_rosetta)]
pub mod rosetta;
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
