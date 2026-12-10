//! Official zero-cost connectors: B3 COTAHIST, BCB SGS/Olinda, IBGE SIDRA and FRED/ALFRED.

pub mod b3_cotahist;
pub mod b3_index;
pub mod bcb;
pub mod clock;
pub(crate) mod common;
pub mod fred_alfred;
pub mod ibge;
pub mod nasdaq_halts;
