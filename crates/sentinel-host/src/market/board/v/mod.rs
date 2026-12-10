//! The PersonalBB parity batch V boards (maps, trade and pricers) of `market.board`,
//! Desktop only, display references in memory (never persisted):
//!
//! | Board | Source | Module |
//! |---|---|---|
//! | `YASQ`, `CDSW`, `SWPM` | pure engines (`sentinel_core::pricing`) on the B3 pré curve, the FRED Treasury curve (BYOK) or a typed flat rate | [`pricers`] |

pub mod pricers;
