//! # sentinel-core
//!
//! Pure, deterministic domain layer of Sentinel. This crate sits at the bottom of
//! the unidirectional layer hierarchy (Rule S1): it depends on **no** other
//! workspace crate and on no UI, HTTP, WebSocket or database library.
//!
//! `SPEC-0001` only bootstraps the static 82-command catalog in [`commands`];
//! bitemporal schemas, entity graph IDs and DataHub contracts land in later specs.

pub mod commands;

/// Stable identifier of this layer, surfaced by the desktop boot health stub.
pub const CRATE_ID: &str = "sentinel-core";
