//! Crypto perpetuals connectors: Binance USD-M and Hyperliquid (SPEC-0007 §4.4).
//!
//! Spot `CC` is not ingested. Every venue quote goes through [`normalize`]: exact tick
//! grids, canonical funding (raw rate and interval kept) and base-asset lot units.

pub mod normalize;

pub mod binance;
pub mod hyperliquid;
pub mod rest;
