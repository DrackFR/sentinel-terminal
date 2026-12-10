//! The PersonalBB parity batch U boards (macro economy) of `market.board`, Desktop only,
//! display references in memory (never persisted):
//!
//! | Board | Source | Module |
//! |---|---|---|
//! | `CYCL` | OECD CLI via FRED/ALFRED (BYOK), IBC-Br (BCB SGS 24364) | [`cycl`] |
//! | `NOWC` | BCB SGS activity indicators (keyless) | [`nowc`] |
//! | `WMA` | IBGE SIDRA IPCA / IPCA-15 / INPC groups (keyless) | [`wma`] |
//! | `ECFC` | BCB Focus, IMF WEO (DBnomics), Fed SEP and Treasury spread (FRED) | [`ecfc`] |
//! | `FEDM` | New York Fed Markets API (keyless) | [`fedm`] |
//! | `FORM` | any FRED/ALFRED or catalogued SGS series | [`form`] |
//! | `WEIF` | index futures, Yahoo (**personal use**) | [`weif`] |
//! | `BECO` | the hub: headline facts of the boards above | [`beco`] |
//!
//! Rule D3: FRED series are read with their ALFRED vintages (`known_at` = the vintage's
//! start, a value replaced before `as_of` is not shown), so a past `as_of` shows the values
//! known then; SGS, SIDRA, Focus, WEO and NY Fed values carry their capture instant (the
//! allowed upper bound when a source publishes no time) and are withheld before it.

pub mod beco;
pub mod cycl;
pub mod ecfc;
pub mod fedm;
pub mod form;
pub mod nowc;
pub mod weif;
pub mod wma;

use std::sync::Arc;

use jiff::civil::Date;
use jiff::{SignedDuration, Timestamp, ToSpan};
use sentinel_core::macro_lab::form::SeriesRef;
use sentinel_core::macro_lab::{last_known, pit, VintPoint};
use sentinel_core::shp1::{
    IndexRowState, MonitorSourceDto, MISSING_CREDENTIAL, NO_SOURCE, STORAGE, VAULT_LOCKED,
};
use sentinel_core::{DataHubTopic, DataProvider, ProviderId, ProviderRequest, SeriesId};
use sentinel_providers::official::bcb::{Bcb, BcbConfig};
use sentinel_providers::official::focus_grid::{FocusAnnual, FocusGrid};
use sentinel_providers::official::fred_alfred::{parse_observations, FredAlfred, FredQuery};
use sentinel_providers::official::nyfed::NyFed;
use sentinel_providers::official::sidra_groups::{SidraCell, SidraGroups};
use sentinel_providers::{HttpGateway, SecretString};

use super::BoardService;
use crate::clock::{rfc3339, HostClock, ProviderClock};
use crate::error::HostError;
use crate::ingest::jobs::API_KEY;
use crate::ingest::macro_sync::FRED_ALFRED;
use crate::ingest::source::{extract_error_code, provider_error_code};
use crate::market::keyed::{Keyed, Snap};
use crate::market::NOT_KNOWN_AS_OF;

/// Official monthly/daily statistics.
const SLOW: SignedDuration = SignedDuration::from_hours(6);
/// NY Fed markets data (published each morning).
const HOURLY: SignedDuration = SignedDuration::from_hours(1);
const RETRY: SignedDuration = SignedDuration::from_secs(60);

/// The connectors of the batch U boards (`None` = no source).
#[derive(Default)]
pub struct USources {
    /// The registry's FRED/ALFRED gateway (the key is read from the vault per fetch).
    pub fred: Option<Arc<HttpGateway>>,
    /// FRED observations URL override (tests); `None` = the public endpoint.
    pub fred_url: Option<String>,
    /// The registry's BCB gateway (SGS).
    pub bcb: Option<Arc<HttpGateway>>,
    pub focus: Option<FocusGrid>,
    pub sidra: Option<SidraGroups>,
    pub nyfed: Option<NyFed>,
}

/// The NY Fed data of one `FEDM` group.
#[derive(Debug, Clone, Default)]
pub struct NyData {
    pub rates: Vec<sentinel_providers::official::nyfed::RefRate>,
    pub history: Vec<sentinel_providers::official::nyfed::RefRate>,
    pub rrp: Vec<sentinel_providers::official::nyfed::RrpOp>,
    pub soma: Vec<sentinel_providers::official::nyfed::SomaRow>,
}

/// The raw-answer caches of the batch U boards.
pub(crate) struct UCaches {
    pub(crate) series: Arc<Keyed<Vec<VintPoint>>>,
    pub(crate) sidra: Arc<Keyed<Vec<SidraCell>>>,
    pub(crate) focus: Arc<Keyed<Vec<FocusAnnual>>>,
    pub(crate) weo: Arc<Keyed<Vec<sentinel_providers::official::dbnomics_search::DbnSeries>>>,
    pub(crate) nyfed: Arc<Keyed<NyData>>,
}

impl UCaches {
    pub(crate) fn new(clock: &Arc<dyn HostClock>) -> Self {
        fn k<V: Send + Sync + 'static>(
            clock: &Arc<dyn HostClock>,
            every: SignedDuration,
            keys: usize,
        ) -> Arc<Keyed<V>> {
            Keyed::new(Arc::clone(clock), every, RETRY, keys)
        }
        Self {
            series: k(clock, SLOW, 256),
            sidra: k(clock, SLOW, 8),
            focus: k(clock, SLOW, 2),
            weo: k(clock, SLOW, 32),
            nyfed: k(clock, HOURLY, 4),
        }
    }
}

/// A snap that failed before any fetch.
pub(crate) fn failed<V>(code: &'static str) -> Snap<V> {
    Snap {
        value: None,
        error: Some(code),
        refreshing: false,
    }
}

/// The combined source block of an answer built from vintage series and snapshots:
/// live when anything is visible at `as_of` (with the latest `known_at`), pending while a
/// fetch runs with nothing visible, else the first failure (or `NOT_KNOWN_AS_OF`).
#[derive(Debug, Default)]
pub(crate) struct Gather {
    pub(crate) refreshing: bool,
    known: Option<Timestamp>,
    error: Option<&'static str>,
    withheld: bool,
}

impl Gather {
    fn seen(&mut self, at: Timestamp) {
        self.known = Some(self.known.map_or(at, |k| k.max(at)));
    }

    /// Records a vintage series and returns its values visible at `as_of` (`None` when
    /// none is).
    pub(crate) fn series(
        &mut self,
        snap: &Snap<Vec<VintPoint>>,
        as_of: Timestamp,
    ) -> Option<Vec<(Date, f64)>> {
        self.refreshing |= snap.refreshing;
        let Some((points, _)) = &snap.value else {
            self.error = self.error.or(snap.error);
            return None;
        };
        let vals = pit(points, as_of);
        match last_known(points, as_of) {
            Some(at) if !vals.is_empty() => {
                self.seen(at);
                Some(vals)
            }
            _ => {
                self.withheld = true;
                None
            }
        }
    }

    /// Records a snapshot (capture-time `known_at`) and returns it when visible.
    pub(crate) fn snap<'a, V>(&mut self, snap: &'a Snap<V>, as_of: Timestamp) -> Option<&'a V> {
        self.refreshing |= snap.refreshing;
        match snap.visible(as_of) {
            Some((v, at)) => {
                self.seen(at);
                Some(v)
            }
            None => {
                self.withheld |= snap.value.is_some();
                if snap.value.is_none() {
                    self.error = self.error.or(snap.error);
                }
                None
            }
        }
    }

    /// Something is visible.
    pub(crate) fn any(&self) -> bool {
        self.known.is_some()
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
        } else if self.refreshing {
        } else if self.withheld {
            dto.state = IndexRowState::Unavailable;
            dto.reason = Some(NOT_KNOWN_AS_OF.to_owned());
        } else {
            dto.state = IndexRowState::Unavailable;
            dto.reason = Some(self.error.unwrap_or(NOT_KNOWN_AS_OF).to_owned());
        }
        dto
    }
}

/// UTC civil date of an instant.
pub(crate) fn utc_date(t: Timestamp) -> Date {
    jiff::tz::TimeZone::UTC.to_datetime(t).date()
}

/// A date's ISO text.
pub(crate) fn iso(d: Date) -> String {
    d.to_string()
}

impl BoardService {
    /// A FRED connector with the vault's key.
    pub(crate) async fn fred_client(&self) -> Result<FredAlfred, &'static str> {
        let Some(gateway) = &self.src.u.fred else {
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
        let secret = SecretString::new(trimmed);
        match &self.src.u.fred_url {
            Some(url) => FredAlfred::with_url(Arc::clone(gateway), secret, url),
            None => FredAlfred::new(Arc::clone(gateway), secret),
        }
        .map_err(|e| provider_error_code(&e))
    }

    /// [`Self::u_series`] of several series at once (cold keys wait in parallel), in order.
    pub(crate) async fn u_many(
        self: &Arc<Self>,
        sids: &[SeriesRef],
        years: i16,
        as_of: Timestamp,
    ) -> Vec<Snap<Vec<VintPoint>>> {
        let handles: Vec<_> = sids
            .iter()
            .map(|sid| {
                let this = Arc::clone(self);
                let sid = sid.clone();
                tokio::spawn(async move { this.u_series(&sid, years, as_of).await })
            })
            .collect();
        let mut out = Vec::with_capacity(handles.len());
        for h in handles {
            out.push(h.await.unwrap_or_else(|_| failed(STORAGE)));
        }
        out
    }

    /// The vintage points of a series over the last `years` years, as known at `as_of`
    /// (FRED: the ALFRED vintages of the 13 months before the cutoff; SGS: the capture).
    pub(crate) async fn u_series(
        self: &Arc<Self>,
        sid: &SeriesRef,
        years: i16,
        as_of: Timestamp,
    ) -> Snap<Vec<VintPoint>> {
        let now = self.clock.now();
        let cutoff_at = as_of.min(now);
        let cutoff = utc_date(cutoff_at);
        let start = cutoff.checked_sub(years.years()).unwrap_or(cutoff);
        match sid.clone() {
            SeriesRef::Fred(id) => {
                if self.src.u.fred.is_none() {
                    return failed(NO_SOURCE);
                }
                let rt = sentinel_core::macro_lab::add_months(cutoff, -13).first_of_month();
                let key = format!("fred:{id}:{years}:{rt}:{cutoff}");
                let this = Arc::clone(self);
                self.u
                    .series
                    .get(&key, move || async move {
                        let client = this.fred_client().await?;
                        fred_points(&client, &id, start, rt, cutoff, cutoff_at).await
                    })
                    .await
            }
            SeriesRef::Sgs(code) => {
                let Some(gateway) = self.src.u.bcb.clone() else {
                    return failed(NO_SOURCE);
                };
                if sentinel_providers::official::bcb::sgs_entry(code).is_none() {
                    return failed(sentinel_core::shp1::INVALID_ARGUMENT);
                }
                let today = utc_date(now);
                let start = today.checked_sub(years.years()).unwrap_or(today);
                let clock = Arc::clone(&self.clock);
                self.u
                    .series
                    .get(&format!("sgs:{code}:{years}"), move || async move {
                        let bcb = Bcb::new(gateway, BcbConfig::default())
                            .map_err(|_| STORAGE)?
                            .with_clock(Arc::new(ProviderClock(Arc::clone(&clock))));
                        sgs_points(&bcb, code, start, today, clock.now()).await
                    })
                    .await
            }
        }
    }
}

async fn fred_points(
    client: &FredAlfred,
    id: &str,
    start: Date,
    rt_start: Date,
    cutoff: Date,
    as_of: Timestamp,
) -> Result<Vec<VintPoint>, &'static str> {
    let pid = ProviderId::new(FRED_ALFRED).map_err(|_| STORAGE)?;
    let query = FredQuery {
        series_id: SeriesId::new(format!("fred.{id}")).map_err(|_| STORAGE)?,
        fred_id: id.to_owned(),
        observation_start: Some(start),
        observation_end: None,
        realtime_start: rt_start.min(cutoff),
        realtime_end: cutoff,
        as_of,
    };
    let raw = client
        .extract_raw(&query)
        .await
        .map_err(|e| extract_error_code(&e))?;
    let mut out = Vec::new();
    for page in &raw.pages {
        let obs = parse_observations(page, &query, &pid).map_err(|e| provider_error_code(&e))?;
        out.extend(obs.into_iter().map(|o| VintPoint {
            date: o.observation_date,
            value: o.value,
            known_at: o.known_at,
            realtime_end: o.realtime_end,
        }));
    }
    Ok(out)
}

async fn sgs_points(
    bcb: &Bcb,
    code: u32,
    start: Date,
    end: Date,
    now: Timestamp,
) -> Result<Vec<VintPoint>, &'static str> {
    let request = ProviderRequest {
        topic: DataHubTopic::MacroPit(
            SeriesId::new(format!("bcb.sgs.{code}")).map_err(|_| STORAGE)?,
        ),
        as_of_date: now,
        start: Some(start),
        end: Some(end),
    };
    let query = bcb.transform_query(&request).map_err(|_| STORAGE)?;
    let raw = bcb
        .extract_raw(&query)
        .await
        .map_err(|e| extract_error_code(&e))?;
    let parsed = bcb
        .parse_payload(&raw)
        .map_err(|e| provider_error_code(&e))?;
    Ok(parsed
        .into_iter()
        .filter(|o| o.observation_date <= end)
        .map(|o| VintPoint {
            date: o.observation_date,
            value: o.value,
            known_at: o.known_at,
            realtime_end: o.realtime_end,
        })
        .collect())
}
