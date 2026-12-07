//! Global multi-exchange EOD and official regulatory filings connectors (SPEC-0010).
//!
//! Plugs into `sentinel-providers` automatically via `build.rs` (`sentinel_has_global`)
//! without modifying `Cargo.toml`, `build.rs`, or `src/lib.rs`.

pub mod cvm;
pub mod eodhd;
pub mod sec_edgar;
pub mod tiingo;
