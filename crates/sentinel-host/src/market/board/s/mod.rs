//! The PersonalBB parity batch S boards (Brazil rates and credit) of `market.board`,
//! Desktop only, display references in memory (never persisted):
//!
//! | Board | Source | Module |
//! |---|---|---|
//! | `SWAP` (and the `GC` Brazil curves) | B3 Taxas de Mercado para Swaps (official, keyless) | [`swap`] |
//! | `BOND` | in-house DU/252 engine (`sentinel_core::rates_br`), no fetch | [`bond`] |
//! | `TD` | brapi Pro Tesouro Direto (BYOK) checked against the engine | [`td`] |
//! | `DEB` | ANBIMA secondary-market file and SND characteristics (official, keyless) | [`deb`] |
//! | `AUCT` | BCB Olinda Selic auctions and US Fiscal Data auctions (official, keyless) | [`auct`] |
//! | `CRED` | FRED ICE BofA OAS / Moody's (BYOK) and ANBIMA debenture spreads | [`cred`] |
//! | `TERMP` | FRED Kim-Wright term premium (BYOK) and the B3 swap real rate | [`termp`] |
//! | `CRPR` | Wikipedia's sovereign rating list (CC BY-SA, keyless) | [`crpr`] |
//! | `TRACE` | FINRA TRACE public monthly volume reports (keyless) | [`trace`] |
//!
//! Rule D3: official series (FRED) are filtered by their own `known_at` /
//! `realtime_end`; files without a publication instant carry their first-capture time
//! (an allowed upper bound) and a capture after `as_of` is withheld.

pub mod auct;
pub mod bond;
pub mod cred;
pub mod crpr;
pub mod deb;
pub mod swap;
pub mod td;
pub mod termp;
pub mod trace;

use std::sync::Arc;

use jiff::civil::Date;
use jiff::{SignedDuration, Timestamp};
use sentinel_core::shp1::{MISSING_CREDENTIAL, NO_SOURCE, STORAGE, VAULT_LOCKED};
use sentinel_core::ProviderId;
use sentinel_providers::official::b3_swap::B3Swap;
use sentinel_providers::official::bcb::Bcb;
use sentinel_providers::official::debentures::Debentures;
use sentinel_providers::official::finra_trace::FinraTrace;
use sentinel_providers::official::fred_alfred::FredAlfred;
use sentinel_providers::official::sovereign_ratings::SovereignRatings;
use sentinel_providers::official::ust_auctions::UstAuctions;
use sentinel_providers::{HttpGateway, SecretString};

use super::BoardService;
use crate::clock::HostClock;
use crate::error::HostError;
use crate::ingest::jobs::API_KEY;
use crate::ingest::macro_sync::FRED_ALFRED;
use crate::ingest::source::provider_error_code;
use crate::market::keyed::Keyed;

/// Daily files and official series.
const DAILY: SignedDuration = SignedDuration::from_hours(3);
/// Monthly or slow pages.
const SLOW: SignedDuration = SignedDuration::from_hours(12);
const RETRY: SignedDuration = SignedDuration::from_secs(60);

/// The connectors of the batch S boards (`None` = no source).
#[derive(Default)]
pub struct SSources {
    pub swap: Option<B3Swap>,
    pub deb: Option<Debentures>,
    pub bcb: Option<Bcb>,
    pub ust: Option<UstAuctions>,
    pub finra: Option<FinraTrace>,
    pub wiki: Option<SovereignRatings>,
    /// FRED gateway (the key is read from the vault per fetch).
    pub fred: Option<Arc<HttpGateway>>,
}

/// The raw-answer caches of the batch S boards.
pub(crate) struct SCaches {
    pub(crate) swap: Arc<Keyed<swap::SwapBundle>>,
    pub(crate) td: Arc<Keyed<td::TdList>>,
    pub(crate) td_hist: Arc<Keyed<Vec<td::TdPoint>>>,
    pub(crate) anbima: Arc<Keyed<deb::AnbimaDay>>,
    pub(crate) snd: Arc<Keyed<Vec<sentinel_providers::official::debentures::SndDeb>>>,
    pub(crate) auct_br: Arc<Keyed<Vec<sentinel_providers::official::bcb::SelicAuctionRow>>>,
    pub(crate) auct_us: Arc<Keyed<Vec<sentinel_providers::official::ust_auctions::UstAuction>>>,
    pub(crate) fred: Arc<Keyed<FredSet>>,
    pub(crate) crpr: Arc<Keyed<sentinel_providers::official::sovereign_ratings::SovRatings>>,
    pub(crate) trace: Arc<Keyed<trace::TraceMonth>>,
}

impl SCaches {
    pub(crate) fn new(clock: &Arc<dyn HostClock>) -> Self {
        fn k<V: Send + Sync + 'static>(
            clock: &Arc<dyn HostClock>,
            every: SignedDuration,
            keys: usize,
        ) -> Arc<Keyed<V>> {
            Keyed::new(Arc::clone(clock), every, RETRY, keys)
        }
        Self {
            swap: k(clock, DAILY, 2),
            td: k(clock, DAILY, 2),
            td_hist: k(clock, DAILY, 32),
            anbima: k(clock, DAILY, 2),
            snd: k(clock, SLOW, 2),
            auct_br: k(clock, DAILY, 8),
            auct_us: k(clock, DAILY, 8),
            fred: k(clock, DAILY, 8),
            crpr: k(clock, SLOW, 2),
            trace: k(clock, SLOW, 16),
        }
    }
}

/// One FRED observation with its vintage window.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Obs {
    pub(crate) date: Date,
    pub(crate) value: f64,
    pub(crate) known_at: Timestamp,
    pub(crate) realtime_end: Option<Timestamp>,
}

/// Series id → observations (or the series' failure code).
pub(crate) type FredSet = std::collections::BTreeMap<String, Result<Vec<Obs>, &'static str>>;

/// The values of a series visible at `as_of`, one per date (the latest vintage known
/// then), sorted by date.
pub(crate) fn visible(obs: &[Obs], as_of: Timestamp) -> Vec<(Date, f64)> {
    let mut by_date: std::collections::BTreeMap<Date, (Timestamp, f64)> =
        std::collections::BTreeMap::new();
    for o in obs {
        if o.known_at <= as_of && o.realtime_end.is_none_or(|end| as_of < end) {
            let e = by_date.entry(o.date).or_insert((o.known_at, o.value));
            if o.known_at >= e.0 {
                *e = (o.known_at, o.value);
            }
        }
    }
    by_date.into_iter().map(|(d, (_, v))| (d, v)).collect()
}

/// São Paulo calendar date of `t`.
pub(crate) fn sp_date(t: Timestamp) -> Date {
    let tz = jiff::tz::TimeZone::get("America/Sao_Paulo").unwrap_or(jiff::tz::TimeZone::UTC);
    t.to_zoned_datetime(tz).date()
}

/// A date as `YYYY-MM-DD`.
pub(crate) fn iso(d: Option<Date>) -> Option<String> {
    d.map(|d| d.to_string())
}

impl BoardService {
    /// The FRED client with the vault's key, or the reason there is none.
    pub(crate) async fn fred(&self) -> Result<FredAlfred, &'static str> {
        let Some(gateway) = &self.src.s.fred else {
            return Err(NO_SOURCE);
        };
        let pid = ProviderId::new(FRED_ALFRED).map_err(|_| STORAGE)?;
        let key = match self.vault.get_secret_internal(&pid, API_KEY).await {
            Ok(Some(key)) => key,
            Ok(None) => return Err(MISSING_CREDENTIAL),
            Err(HostError::VaultLocked) => return Err(VAULT_LOCKED),
            Err(_) => return Err(STORAGE),
        };
        let trimmed = key.expose_secret().trim();
        if trimmed.is_empty() {
            return Err(MISSING_CREDENTIAL);
        }
        FredAlfred::new(Arc::clone(gateway), SecretString::new(trimmed))
            .map_err(|e| provider_error_code(&e))
    }

    /// FRED series `ids` from `start` (one cache key per set), fetched with the vault's
    /// key; a missing key fails the whole set.
    pub(crate) async fn fred_set(
        self: &Arc<Self>,
        key: &str,
        ids: Vec<&'static str>,
        start: Date,
    ) -> crate::market::keyed::Snap<FredSet> {
        let this = Arc::clone(self);
        self.s
            .fred
            .get(key, move || async move {
                let client = this.fred().await?;
                let now = this.clock.now();
                let today = sp_date(now);
                let mut out = FredSet::new();
                let mut ok = false;
                for id in ids {
                    let r = crate::market::fetch_fred(&client, id, start, today, now)
                        .await
                        .map(|pts| {
                            pts.into_iter()
                                .map(|p| Obs {
                                    date: p.date,
                                    value: p.value,
                                    known_at: p.known_at,
                                    realtime_end: p.realtime_end,
                                })
                                .collect::<Vec<_>>()
                        });
                    ok |= r.is_ok();
                    out.insert(id.to_owned(), r);
                }
                if ok {
                    Ok(out)
                } else {
                    Err(out
                        .values()
                        .find_map(|r| r.as_ref().err().copied())
                        .unwrap_or(NO_SOURCE))
                }
            })
            .await
    }
}
