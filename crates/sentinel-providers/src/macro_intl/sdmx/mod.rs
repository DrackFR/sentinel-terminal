//! Shared SDMX layer (SPEC-0033 §4.5): key grammar, status-flag mapping, URL dialects,
//! the SDMX-CSV decoder (OECD, BIS) and the JSON-stat 2.0 decoder (Eurostat).

pub mod csv;
pub mod jsonstat;
pub mod key;
pub mod status;
pub mod url;

pub use csv::{decode_sdmx_csv, CsvObs, CsvRequest, CsvSeries, CsvValue, SeriesAttrs};
pub use jsonstat::{decode_jsonstat, JsonStatObs, JsonStatSeries};
pub use key::{FlowRef, SeriesKey};
pub use status::{eurostat_flags, sdmx_flags, worldbank_flags, FlagOutcome};
