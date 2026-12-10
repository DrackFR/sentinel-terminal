//! The PersonalBB parity batch T boards (FX and global flows) of `market.board`, Desktop
//! only, display references in memory (never persisted):
//!
//! | Board | Source | Module |
//! |---|---|---|
//! | `USD` | FRED broad dollar (BYOK), BCB SGS PTAX and FX flow (keyless), brapi Pro DDI | [`usd`] |
//! | `LIQ` | FRED Fed balance sheet, RRP, TGA, M2 (BYOK); BCB SGS M2/M4 | [`liq`] |
//! | `FLOW` | B3 BDI investor participation; BCB SGS contracted FX flow (keyless) | [`flow`] |
//! | `FRD`, `FXFM`, `FXFC`, `ALLQ` FX | FRED H.10 + rates (BYOK), BCB PTAX/Focus, ECB, brapi Pro, Yahoo (personal use) | [`fx`] |
//! | `BRMFX` | brapi Pro catalogues and quotes (BYOK) | [`brmfx`] |
//! | `SDRV` | DTCC public dissemination end-of-day files (keyless) | [`sdrv`] |
//! | `FEDS` | Federal Reserve Board feeds and documents (keyless) | [`feds`] |
//!
//! Official series are read whole and cached by key; every answer carries its capture
//! time and one captured after `as_of` is withheld (Rule D3). The maths lives in
//! `sentinel_core::fxmath` / `sentinel_core::fedtone`.

pub mod brmfx;
pub mod feds;
pub mod flow;
pub mod fx;
pub mod liq;
pub mod sdrv;
pub mod usd;

use std::sync::Arc;

use jiff::civil::Date;
use jiff::{SignedDuration, ToSpan};
use sentinel_core::shp1::{MISSING_CREDENTIAL, STORAGE, VAULT_LOCKED};
use sentinel_core::ProviderId;
use sentinel_providers::official::b3_bdi::B3Bdi;
use sentinel_providers::official::dtcc_ppd::DtccPpd;
use sentinel_providers::official::ecb_fx::{EcbFx, EcbRates};
use sentinel_providers::official::fed_feeds::FedFeeds;
use sentinel_providers::official::fred_alfred::FredAlfred;
use sentinel_providers::official::sgs_any::{FocusStat, SgsAny};
use sentinel_providers::{HttpGateway, SecretString};

use crate::clock::HostClock;
use crate::error::HostError;
use crate::ingest::jobs::API_KEY;
use crate::ingest::macro_sync::FRED_ALFRED;
use crate::ingest::source::provider_error_code;
use crate::market::board::BoardService;
use crate::market::keyed::Keyed;
use crate::market::keyed::Snap;

/// Daily official series.
const DAILY: SignedDuration = SignedDuration::from_hours(3);
/// Feeds and quotes.
const QUICK: SignedDuration = SignedDuration::from_mins(2);
/// Published documents and end-of-day files (never change).
const STATIC: SignedDuration = SignedDuration::from_hours(24);
const RETRY: SignedDuration = SignedDuration::from_secs(60);

/// A dated series, ascending.
pub type Series = Vec<(Date, f64)>;

/// The connectors of the batch T boards (`None` = no source).
#[derive(Default)]
pub struct TSources {
    pub sgs: Option<SgsAny>,
    /// The registry's FRED gateway (the key is read from the vault per fetch).
    pub fred: Option<Arc<HttpGateway>>,
    /// FRED endpoint override (tests).
    pub fred_url: Option<String>,
    pub fed: Option<FedFeeds>,
    pub ecb: Option<EcbFx>,
    pub bdi: Option<B3Bdi>,
    pub dtcc: Option<DtccPpd>,
}

/// The raw-answer caches of the batch T boards.
pub(crate) struct TCaches {
    pub(crate) sgs: Arc<Keyed<Series>>,
    pub(crate) fred: Arc<Keyed<Series>>,
    pub(crate) focus: Arc<Keyed<Vec<FocusStat>>>,
    pub(crate) ecb: Arc<Keyed<EcbRates>>,
    pub(crate) bdi: Arc<Keyed<flow::B3Flow>>,
    pub(crate) sdr: Arc<Keyed<sdrv::SdrDay>>,
    pub(crate) fed_list: Arc<Keyed<Vec<sentinel_providers::official::fed_feeds::FedItem>>>,
    pub(crate) fed_doc: Arc<Keyed<feds::DocScore>>,
    pub(crate) mfx_cat: Arc<Keyed<Vec<sentinel_providers::brapi::mfx::CatalogItem>>>,
    pub(crate) mfx_quotes: Arc<Keyed<Vec<sentinel_providers::brapi::mfx::MfxQuote>>>,
    pub(crate) ddi: Arc<Keyed<Vec<sentinel_providers::brapi::derivs::FutureContract>>>,
    pub(crate) yahoo: Arc<Keyed<Vec<sentinel_providers::personal::yahoo::YahooBatchQuote>>>,
}

impl TCaches {
    pub(crate) fn new(clock: &Arc<dyn HostClock>) -> Self {
        fn k<V: Send + Sync + 'static>(
            clock: &Arc<dyn HostClock>,
            every: SignedDuration,
            keys: usize,
        ) -> Arc<Keyed<V>> {
            Keyed::new(Arc::clone(clock), every, RETRY, keys)
        }
        Self {
            sgs: k(clock, DAILY, 64),
            fred: k(clock, DAILY, 128),
            focus: k(clock, DAILY, 4),
            ecb: k(clock, DAILY, 2),
            bdi: k(clock, DAILY, 2),
            sdr: k(clock, STATIC, 6),
            fed_list: k(clock, QUICK * 10, 8),
            fed_doc: k(clock, STATIC * 30, 512),
            mfx_cat: k(clock, DAILY, 32),
            mfx_quotes: k(clock, QUICK, 64),
            ddi: k(clock, DAILY, 2),
            yahoo: k(clock, SignedDuration::from_secs(60), 32),
        }
    }
}

/// UTC date of the host clock.
pub(crate) fn today(svc: &BoardService) -> Date {
    svc.clock
        .now()
        .to_zoned_datetime(jiff::tz::TimeZone::UTC)
        .date()
}

/// `years` back from today (at least 1, at most 30).
pub(crate) fn since(svc: &BoardService, years: i64) -> Date {
    let t = today(svc);
    t.checked_sub(years.clamp(1, 30).years()).unwrap_or(t)
}

/// Years of a `1Y`…`30Y` parameter.
pub(crate) fn years_param(v: Option<String>, default: i64) -> i64 {
    v.and_then(|s| s.trim_end_matches('Y').parse::<i64>().ok())
        .filter(|y| (1..=30).contains(y))
        .unwrap_or(default)
}

impl BoardService {
    /// The FRED connector with the vault's key, or the reason there is none.
    pub(crate) async fn t_fred(&self) -> Result<FredAlfred, &'static str> {
        let Some(gateway) = &self.src.t.fred else {
            return Err(sentinel_core::shp1::NO_SOURCE);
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
        match &self.src.t.fred_url {
            Some(url) => FredAlfred::with_url(Arc::clone(gateway), secret, url),
            None => FredAlfred::new(Arc::clone(gateway), secret),
        }
        .map_err(|e| provider_error_code(&e))
    }

    /// A FRED series (latest vintage) from `start`, cached by `(id, start, frequency)`.
    pub(crate) async fn t_fred_series(
        self: &Arc<Self>,
        id: &'static str,
        start: Date,
        frequency: Option<&'static str>,
    ) -> Snap<Series> {
        let key = format!("{id}:{start}:{}", frequency.unwrap_or("-"));
        let this = Arc::clone(self);
        self.t
            .fred
            .get(&key, move || async move {
                let client = this.t_fred().await?;
                client
                    .fetch_latest(id, start, frequency)
                    .await
                    .map_err(|e| provider_error_code(&e))
            })
            .await
    }

    /// Several FRED series at once (cold keys are fetched in parallel).
    pub(crate) async fn t_fred_many(
        self: &Arc<Self>,
        ids: &[&'static str],
        start: Date,
        frequency: Option<&'static str>,
    ) -> Vec<Snap<Series>> {
        let handles: Vec<_> = ids
            .iter()
            .map(|id| {
                let (this, id) = (Arc::clone(self), *id);
                tokio::spawn(async move { this.t_fred_series(id, start, frequency).await })
            })
            .collect();
        joined(handles).await
    }

    /// Several SGS series at once.
    pub(crate) async fn t_sgs_many(
        self: &Arc<Self>,
        codes: &[u32],
        start: Date,
    ) -> Vec<Snap<Series>> {
        let handles: Vec<_> = codes
            .iter()
            .map(|code| {
                let (this, code) = (Arc::clone(self), *code);
                tokio::spawn(async move { this.t_sgs(code, start).await })
            })
            .collect();
        joined(handles).await
    }

    /// An SGS series from `start`, cached by `(code, start)`.
    pub(crate) async fn t_sgs(self: &Arc<Self>, code: u32, start: Date) -> Snap<Series> {
        let key = format!("{code}:{start}");
        let src = self.src.t.sgs.clone();
        let end = today(self);
        self.t
            .sgs
            .get(&key, move || async move {
                let Some(sgs) = src else {
                    return Err(sentinel_core::shp1::NO_SOURCE);
                };
                sgs.series(code, start, end)
                    .await
                    .map_err(|e| provider_error_code(&e))
            })
            .await
    }
}

/// The snapshots of spawned reads, in order (a failed task reads as a storage error).
async fn joined<V>(handles: Vec<tokio::task::JoinHandle<Snap<V>>>) -> Vec<Snap<V>> {
    let mut out = Vec::with_capacity(handles.len());
    for h in handles {
        out.push(h.await.unwrap_or(Snap {
            value: None,
            error: Some(STORAGE),
            refreshing: false,
        }));
    }
    out
}

/// The last value on or before `d`.
pub(crate) fn at_or_before(s: &[(Date, f64)], d: Date) -> Option<f64> {
    s.iter().rev().find(|(x, _)| *x <= d).map(|(_, v)| *v)
}

/// `% change` of the last value against the value on or before `days` calendar days
/// earlier (`None` days = the last value of the previous year).
pub(crate) fn pct_change(s: &[(Date, f64)], days: Option<i64>) -> Option<f64> {
    let (last_d, last) = *s.last()?;
    let base = match days {
        Some(n) => at_or_before(s, last_d.checked_sub(n.days()).ok()?)?,
        None => at_or_before(s, Date::new(last_d.year() - 1, 12, 31).ok()?)?,
    };
    (base != 0.0).then(|| (last / base - 1.0) * 100.0)
}

/// Sums of daily values per ISO week (keyed by its Monday) or per month (keyed by the
/// 1st): `(period start, sum, days)`.
pub(crate) fn resample_sum(s: &[(Date, f64)], weekly: bool) -> Vec<(Date, f64, usize)> {
    let mut out: Vec<(Date, f64, usize)> = Vec::new();
    for (d, v) in s {
        let key = if weekly {
            d.checked_sub(i64::from(d.weekday().to_monday_zero_offset()).days())
                .unwrap_or(*d)
        } else {
            d.first_of_month()
        };
        match out.last_mut() {
            Some((k, sum, n)) if *k == key => {
                *sum += v;
                *n += 1;
            }
            _ => out.push((key, *v, 1)),
        }
    }
    out
}

/// Sum of the values in `(last − days, last]`.
pub(crate) fn trailing_sum(s: &[(Date, f64)], days: i64) -> Option<(f64, Date)> {
    let (last, _) = *s.last()?;
    let from = last.checked_sub(days.days()).ok()?;
    Some((
        s.iter().filter(|(d, _)| *d > from).map(|(_, v)| v).sum(),
        last,
    ))
}

/// Sum of the values of the last observation's calendar year.
pub(crate) fn ytd_sum(s: &[(Date, f64)]) -> Option<f64> {
    let (last, _) = *s.last()?;
    Some(
        s.iter()
            .filter(|(d, _)| d.year() == last.year())
            .map(|(_, v)| v)
            .sum(),
    )
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::float_cmp)]
    use super::*;

    fn d(y: i16, m: i8, day: i8) -> Date {
        Date::constant(y, m, day)
    }

    #[test]
    fn series_helpers() {
        let s = vec![
            (d(2025, 12, 31), 100.0),
            (d(2026, 12, 1), 105.0),
            (d(2026, 12, 8), 110.0),
        ];
        assert!((pct_change(&s, None).unwrap() - 10.0).abs() < 1e-9);
        assert!((pct_change(&s, Some(7)).unwrap() - 4.761_904_761_904_762).abs() < 1e-9);
        let w = resample_sum(&s, true);
        assert_eq!(w.len(), 3);
        assert_eq!(w[2].0, d(2026, 12, 7));
        let m = resample_sum(&s, false);
        assert_eq!(m[1], (d(2026, 12, 1), 215.0, 2));
        assert_eq!(trailing_sum(&s, 365).unwrap().0, 315.0);
        assert_eq!(trailing_sum(&s, 30).unwrap().0, 215.0);
        assert_eq!(ytd_sum(&s), Some(215.0));
        assert_eq!(years_param(Some("5Y".into()), 3), 5);
        assert_eq!(years_param(Some("99Y".into()), 3), 3);
    }
}
