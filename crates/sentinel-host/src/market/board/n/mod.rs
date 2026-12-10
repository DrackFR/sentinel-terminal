//! The PersonalBB parity batch N boards (company events, credit and alternative data) of
//! `market.board`, Desktop only, display references in memory (never persisted):
//!
//! | Board | Source | Module |
//! |---|---|---|
//! | `ATTN` | Wikimedia Pageviews (official, keyless) | [`attn`] |
//! | `BANKS` | BCB IF.data quarterly reports (official, keyless) | [`banks`] |
//! | `CO2` | Climate TRACE (keyless beta, CC BY 4.0) | [`co2`] |
//! | `GOVC` | PNCP contract search (keyless); issuer CNPJ from the CVM FCA | `govc` |
//! | `RATG` | CVM IPE filings (official) | `ratg` |
//! | `SETOR` | B3 index portfolio (IBrA, keyless) and brapi Pro multiples (BYOK) | [`setor`] |
//! | `MNA` | SEC EDGAR full-text search (declared User-Agent) and CVM IPE | `mna` |

pub mod attn;
pub mod banks;
pub mod co2;
#[cfg(sentinel_has_global)]
pub mod cvm;
#[cfg(sentinel_has_global)]
pub mod govc;
#[cfg(sentinel_has_global)]
pub mod mna;
#[cfg(sentinel_has_global)]
pub mod ratg;
pub mod setor;

use std::sync::Arc;

use jiff::{SignedDuration, Timestamp};
use sentinel_core::shp1::{IndexRowState, MonitorSourceDto};
use sentinel_providers::official::climatetrace::{ClimateTrace, CtCountry};
use sentinel_providers::official::ifdata::{IfData, IfIndex, IfValues};
use sentinel_providers::official::pncp::{Contracts, Pncp};
use sentinel_providers::official::sec_efts::{Filing, SecEfts};
use sentinel_providers::official::wikimedia::{DayViews, Wikimedia};

use crate::clock::{rfc3339, HostClock};
use crate::market::keyed::{Keyed, Snap};
use crate::market::NOT_KNOWN_AS_OF;

/// Daily or slower official data.
const DAILY: SignedDuration = SignedDuration::from_hours(6);
/// Quarterly files.
const WEEKLY: SignedDuration = SignedDuration::from_hours(24 * 7);
const RETRY: SignedDuration = SignedDuration::from_secs(60);

/// The connectors of the batch N boards (`None` = no source).
#[derive(Default)]
pub struct NSources {
    pub b3index: Option<sentinel_providers::official::b3_sector::B3Index>,
    pub wikimedia: Option<Wikimedia>,
    pub ifdata: Option<IfData>,
    pub climate: Option<ClimateTrace>,
    pub pncp: Option<Pncp>,
    pub efts: Option<SecEfts>,
    /// CVM Dados Abertos (FCA links, IPE filings).
    #[cfg(sentinel_has_global)]
    pub cvm: Option<Arc<sentinel_providers::global::cvm::CvmDadosAbertos>>,
}

/// Climate TRACE owner-search hits: `(owner id, name)`.
type OwnerHits = Vec<(String, Option<String>)>;

/// The raw-answer caches of the batch N boards.
pub(crate) struct NCaches {
    pub(crate) attn: Arc<Keyed<Vec<DayViews>>>,
    pub(crate) if_index: Arc<Keyed<IfIndex>>,
    pub(crate) if_quarter: Arc<Keyed<IfValues>>,
    pub(crate) co2: Arc<Keyed<co2::Co2Bundle>>,
    pub(crate) co2_search: Arc<Keyed<OwnerHits>>,
    pub(crate) co2_country: Arc<Keyed<CtCountry>>,
    pub(crate) govc: Arc<Keyed<Contracts>>,
    pub(crate) members: Arc<Keyed<Vec<sentinel_providers::official::b3_sector::Member>>>,
    pub(crate) fundamentals: Arc<Keyed<Vec<sentinel_providers::brapi::fundamentals::Multiples>>>,
    pub(crate) mna_us: Arc<Keyed<std::collections::BTreeMap<String, Filing>>>,
    #[cfg(sentinel_has_global)]
    pub(crate) issuer: Arc<Keyed<cvm::Issuer>>,
    #[cfg(sentinel_has_global)]
    pub(crate) ipe: Arc<Keyed<Vec<cvm::IpeDoc>>>,
}

impl NCaches {
    pub(crate) fn new(clock: &Arc<dyn HostClock>) -> Self {
        fn k<V: Send + Sync + 'static>(
            clock: &Arc<dyn HostClock>,
            every: SignedDuration,
            keys: usize,
        ) -> Arc<Keyed<V>> {
            Keyed::new(Arc::clone(clock), every, RETRY, keys)
        }
        Self {
            attn: k(clock, DAILY, 128),
            if_index: k(clock, DAILY, 2),
            if_quarter: k(clock, WEEKLY, 16),
            co2: k(clock, WEEKLY, 32),
            co2_search: k(clock, WEEKLY, 16),
            co2_country: k(clock, WEEKLY, 16),
            govc: k(clock, DAILY, 32),
            members: k(clock, DAILY, 2),
            fundamentals: k(clock, DAILY, 32),
            mna_us: k(clock, SignedDuration::from_mins(30), 8),
            #[cfg(sentinel_has_global)]
            issuer: k(clock, WEEKLY, 64),
            #[cfg(sentinel_has_global)]
            ipe: k(clock, DAILY, 8),
        }
    }
}

/// The combined source block of an answer read from several cache keys: live when any
/// key is visible at `as_of` (the latest capture time), pending while any refreshes
/// with nothing visible, else the last failure (or `NOT_KNOWN_AS_OF`).
#[derive(Debug, Default)]
pub(crate) struct Agg {
    pub(crate) refreshing: bool,
    known: Option<Timestamp>,
    error: Option<&'static str>,
    withheld: bool,
}

impl Agg {
    /// Records `snap` and returns its value visible at `as_of`.
    pub(crate) fn add<'a, V>(&mut self, snap: &'a Snap<V>, as_of: Timestamp) -> Option<&'a V> {
        self.refreshing |= snap.refreshing;
        match snap.visible(as_of) {
            Some((v, at)) => {
                self.known = Some(self.known.map_or(at, |k| k.max(at)));
                Some(v)
            }
            None => {
                self.withheld |= snap.value.is_some();
                if snap.value.is_none() {
                    self.error = snap.error.or(self.error);
                }
                None
            }
        }
    }

    /// The source block.
    pub(crate) fn source(&self, provider: &str, personal_use: bool) -> MonitorSourceDto {
        let mut dto = MonitorSourceDto {
            state: IndexRowState::Pending,
            reason: None,
            source: Some(provider.to_owned()),
            personal_use,
            known_at: None,
            delay_minutes: None,
        };
        if let Some(at) = self.known {
            dto.state = IndexRowState::Live;
            dto.known_at = Some(rfc3339(at));
        } else if self.withheld {
            dto.state = IndexRowState::Unavailable;
            dto.reason = Some(NOT_KNOWN_AS_OF.to_owned());
        } else if let Some(code) = self.error {
            dto.state = IndexRowState::Unavailable;
            dto.reason = Some(code.to_owned());
        } else if !self.refreshing {
            dto.state = IndexRowState::Unavailable;
            dto.reason = Some(NOT_KNOWN_AS_OF.to_owned());
        }
        dto
    }
}

/// Folds accents and case (`Classificação` → `classificacao`) for keyword rules.
#[must_use]
pub fn fold(text: &str) -> String {
    text.chars()
        .map(|c| match c {
            'á' | 'à' | 'â' | 'ã' | 'ä' | 'Á' | 'À' | 'Â' | 'Ã' | 'Ä' => 'a',
            'é' | 'è' | 'ê' | 'ë' | 'É' | 'È' | 'Ê' | 'Ë' => 'e',
            'í' | 'ì' | 'î' | 'ï' | 'Í' | 'Ì' | 'Î' | 'Ï' => 'i',
            'ó' | 'ò' | 'ô' | 'õ' | 'ö' | 'Ó' | 'Ò' | 'Ô' | 'Õ' | 'Ö' => 'o',
            'ú' | 'ù' | 'û' | 'ü' | 'Ú' | 'Ù' | 'Û' | 'Ü' => 'u',
            'ç' | 'Ç' => 'c',
            'ñ' | 'Ñ' => 'n',
            c => c.to_ascii_lowercase(),
        })
        .collect()
}
