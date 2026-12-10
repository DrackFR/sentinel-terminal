//! Official zero-cost connectors: B3 COTAHIST, BCB SGS/Olinda, IBGE SIDRA and FRED/ALFRED.

pub mod b3_bdi;
pub mod b3_cotahist;
pub mod b3_index;
pub mod b3_sector;
pub mod bcb;
pub mod brasilapi;
pub mod cboe_vx;
pub mod cftc;
pub mod climatetrace;
pub mod clock;
pub(crate) mod common;
pub mod dbnomics_search;
pub mod defillama;
pub mod dtcc_ppd;
pub mod ecb_fx;
pub mod fear_greed;
pub mod fed_feeds;
pub mod fred_alfred;
pub mod ibge;
pub mod ifdata;
pub(crate) mod jsonx;
pub mod nasdaq_halts;
pub mod pncp;
pub mod sec_efts;
pub mod sgs_any;
pub mod wikimedia;
