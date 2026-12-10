//! The PersonalBB parity batch V boards (maps, trade and pricers) of `market.board`,
//! Desktop only, display references in memory (never persisted):
//!
//! | Board | Source | Module |
//! |---|---|---|
//! | `YASQ`, `CDSW`, `SWPM` | pure engines (`sentinel_core::pricing`) on the B3 pré curve, the FRED Treasury curve (BYOK) or a typed flat rate | [`pricers`] |
//! | `TRAN` | CVM IPE filings (official), the `RATG` files and issuer link | `tran` |
//! | `GEO` | GDELT DOC 2.0 (free, keyless; one request per five seconds) | [`geo`] |
//! | `MAP` | IMF PortWatch chokepoints (free, keyless ArcGIS services) | [`map`] |
//! | `TV` | YouTube channel live pages (**personal use**, off by default) | [`tv`] |

pub mod geo;
pub mod map;
pub mod pricers;
#[cfg(sentinel_has_global)]
pub mod tran;
pub mod tv;

use std::sync::Arc;

use jiff::SignedDuration;
use sentinel_providers::official::gdelt::Gdelt;
use sentinel_providers::official::portwatch::{ChokeDay, Chokepoint, PortWatch};
use sentinel_providers::personal::youtube::{LivePage, YouTubeLive};

use crate::clock::HostClock;
use crate::market::keyed::Keyed;

/// News flow refresh.
const NEWS: SignedDuration = SignedDuration::from_mins(30);
/// PortWatch publishes once a day, about a week behind.
const DAILY: SignedDuration = SignedDuration::from_hours(12);
const RETRY: SignedDuration = SignedDuration::from_secs(60);
/// A broadcast that just ended is noticed within half a minute.
const LIVE: SignedDuration = SignedDuration::from_secs(30);

/// The connectors of the batch V boards (`None` = no source).
#[derive(Default)]
pub struct VSources {
    pub gdelt: Option<Gdelt>,
    pub portwatch: Option<PortWatch>,
    /// Personal use: `Some` only while personal-use sources are on.
    pub youtube: Option<YouTubeLive>,
}

/// The raw-answer caches of the batch V boards.
pub(crate) struct VCaches {
    pub(crate) gdelt: Arc<Keyed<geo::GeoData>>,
    pub(crate) choke_db: Arc<Keyed<Vec<Chokepoint>>>,
    pub(crate) choke_days: Arc<Keyed<Vec<ChokeDay>>>,
    pub(crate) tv: Arc<Keyed<LivePage>>,
}

impl VCaches {
    pub(crate) fn new(clock: &Arc<dyn HostClock>) -> Self {
        Self {
            gdelt: Keyed::new(Arc::clone(clock), NEWS, RETRY, 32),
            choke_db: Keyed::new(Arc::clone(clock), DAILY, RETRY, 1),
            choke_days: Keyed::new(Arc::clone(clock), DAILY, RETRY, 1),
            tv: Keyed::new(Arc::clone(clock), LIVE, LIVE, 64),
        }
    }
}
