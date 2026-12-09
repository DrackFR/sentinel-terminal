//! Demand-driven ingestion: daily OHLCV (SPEC-0026 §0.5.5, §0.5.6) and issuer
//! fundamentals (vertical slice 2, SPEC-0026 §0.5.3 note).

pub(crate) mod filter;
pub mod floor;
pub mod fundamentals;
pub mod jobs;
pub mod metered;
pub(crate) mod need;
pub mod quota;
pub mod route;
pub mod source;
pub(crate) mod statefile;
pub(crate) mod storage_writer;
