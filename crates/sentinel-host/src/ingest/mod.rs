//! Demand-driven OHLCV ingestion (SPEC-0026 §0.5.5, §0.5.6).

pub(crate) mod filter;
pub mod floor;
pub mod jobs;
pub mod metered;
pub(crate) mod need;
pub mod quota;
pub mod route;
pub mod source;
pub(crate) mod statefile;
pub(crate) mod storage_writer;
