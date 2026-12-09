//! US federal statistics providers (SPEC-0034): BLS, BEA, EIA, FiscalData and CFTC COT.
//!
//! Every connector implements `sentinel_core::DataProvider` for `macro:pit:<SERIES>`,
//! routes outbound HTTP through the shared [`crate::http::HttpGateway`], and attributes
//! `known_at` conservatively under Rule D3 via [`common::release::ReleaseSource`] and
//! [`common::fold::fold_us_capture`].

pub mod bea;
pub mod bls;
pub mod common;
pub mod eia;

pub use common::ids::{format_series_id, parse_series_id, UsSeriesKey};
