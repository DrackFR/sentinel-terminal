//! `sentinel-host`: Sentinel's out-of-process composition host (ADR-0001, SPEC-0026 M1).
//!
//! M1 serves real daily OHLCV on demand: a `provider.trigger_sync` request from the
//! desktop is checked (route, credentials, identity, need, quota), fetched from brapi
//! (B3) or Tiingo (US) with the user's BYOK key from the vault, filtered for Rule D3 and
//! written through the single Parquet writer. The desktop reads the bars over Arrow.
//!
//! No crate depends on this one; peers speak `sentinel_core::shp1` over a local pipe or
//! socket.

pub mod cli;
pub mod clock;
#[cfg(all(sentinel_has_global, sentinel_has_rosetta))]
pub mod company;
pub mod config;
pub mod error;
pub mod events;
pub mod identity;
pub mod ingest;
pub mod ipc;
pub mod logging;
pub mod market;
pub mod mcp;
pub mod mcp_data;
pub mod portfolio;
pub mod research;
#[cfg(sentinel_has_rosetta)]
pub mod rosetta_host;
pub mod runtime;
pub mod tools;
pub mod utility;
pub mod vault;

pub use runtime::{Host, HostHandle, HostRuntimeBuilder};
