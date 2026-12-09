//! Demand-driven ingestion: daily OHLCV (SPEC-0026 §0.5.5, §0.5.6), issuer
//! fundamentals (vertical slice 2, SPEC-0026 §0.5.3 note) and macro series and the
//! economic calendar (vertical slice 3, `provider.trigger_macro_sync`).

pub(crate) mod filter;
pub mod floor;
pub mod fundamentals;
pub mod jobs;
pub mod macro_sync;
pub mod metered;
pub(crate) mod need;
pub mod quota;
pub mod route;
pub mod source;
pub(crate) mod statefile;
pub(crate) mod storage_writer;
