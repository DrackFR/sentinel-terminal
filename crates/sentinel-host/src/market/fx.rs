//! The `FX` monitor behind the Desktop-only `market.fx_snapshot` op (SPEC-0021
//! Amendment A5): majors, a few emerging-market dollar pairs and the BRL crosses.
//!
//! Sources:
//! * personal-use sources **on**: one batched Yahoo `/v7/finance/quote` for every pair
//!   (`EURUSD=X`, …) every 60 s: spot, previous close, open, day and 52-week ranges;
//! * always (keyless, official): the BCB PTAX sell fixings (SGS 1 USD, SGS 21619 EUR),
//!   hourly. They serve `USDBRL`, `EURBRL` and the PTAX cross `EURUSD` whenever Yahoo is
//!   off or has no value for the pair; every other pair is then `NO_SOURCE`.
//!
//! In memory only (display references, never persisted). Rule D3: Yahoo values carry
//! their capture time; a PTAX fixing carries the provider's `known_at` (never earlier
//! than its publication); a value not yet known at the request's `as_of` is withheld.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use jiff::civil::Date;
use jiff::{SignedDuration, Timestamp, ToSpan};
use sentinel_core::provider::DataProvider;
use sentinel_core::shp1::{
    FxRowDto, FxSnapshotReq, FxSnapshotResp, IndexRowState, INVALID_ARGUMENT, NO_SOURCE, STORAGE,
    UNIVERSE_FX_DEFAULT,
};
use sentinel_core::{DataHubTopic, ProviderRequest, SeriesId};
use sentinel_providers::official::bcb::{Bcb, BcbConfig};
use sentinel_providers::personal::yahoo::{Yahoo, YahooBatchQuote};
use sentinel_providers::HttpGateway;
use tokio::sync::watch;

use super::NOT_KNOWN_AS_OF;
use crate::clock::{rfc3339, HostClock, ProviderClock};
use crate::ingest::source::{extract_error_code, provider_error_code};

/// Yahoo cadence.
const QUOTE_EVERY: SignedDuration = SignedDuration::from_secs(60);
/// PTAX cadence.
const PTAX_EVERY: SignedDuration = SignedDuration::from_hours(1);
/// How long a cold request waits.
const COLD_WAIT: Duration = Duration::from_secs(6);
/// PTAX lookback (covers long holidays).
const PTAX_DAYS: i64 = 20;
/// SGS code of the USD PTAX sell fixing.
const SGS_USD: &str = "bcb.sgs.1";
/// SGS code of the EUR PTAX sell fixing.
const SGS_EUR: &str = "bcb.sgs.21619";

/// How a row falls back to PTAX.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Ptax {
    /// No official fallback.
    None,
    /// BRL per USD.
    UsdBrl,
    /// BRL per EUR.
    EurBrl,
    /// USD per EUR (EUR PTAX / USD PTAX of the same date).
    EurUsd,
}

/// One pair of the `FX.DEFAULT` universe (mirrors `widgets/derivs/data/fx.ts`).
#[derive(Debug, Clone, Copy)]
pub struct FxSpec {
    pub base: &'static str,
    pub quote: &'static str,
    /// `major`, `em` or `brl`.
    pub group: &'static str,
    pub ptax: Ptax,
}

const fn pair(base: &'static str, quote: &'static str, group: &'static str) -> FxSpec {
    FxSpec {
        base,
        quote,
        group,
        ptax: Ptax::None,
    }
}

/// The `FX.DEFAULT` universe.
pub const FX_DEFAULT: [FxSpec; 17] = [
    FxSpec {
        ptax: Ptax::EurUsd,
        ..pair("EUR", "USD", "major")
    },
    pair("GBP", "USD", "major"),
    pair("USD", "JPY", "major"),
    pair("USD", "CHF", "major"),
    pair("AUD", "USD", "major"),
    pair("USD", "CAD", "major"),
    pair("NZD", "USD", "major"),
    pair("USD", "CNY", "em"),
    pair("USD", "MXN", "em"),
    pair("USD", "INR", "em"),
    FxSpec {
        ptax: Ptax::UsdBrl,
        ..pair("USD", "BRL", "brl")
    },
    FxSpec {
        ptax: Ptax::EurBrl,
        ..pair("EUR", "BRL", "brl")
    },
    pair("GBP", "BRL", "brl"),
    pair("CHF", "BRL", "brl"),
    pair("JPY", "BRL", "brl"),
    pair("CNY", "BRL", "brl"),
    pair("ARS", "BRL", "brl"),
];

impl FxSpec {
    /// `EURUSD`.
    #[must_use]
    pub fn id(&self) -> String {
        format!("{}{}", self.base, self.quote)
    }

    /// Yahoo symbol (`EURUSD=X`).
    #[must_use]
    pub fn yahoo(&self) -> String {
        format!("{}{}=X", self.base, self.quote)
    }
}

/// One PTAX fixing.
#[derive(Debug, Clone, Copy)]
struct Fixing {
    date: Date,
    value: f64,
    known_at: Timestamp,
}

#[derive(Debug, Default)]
struct Cache {
    quotes: HashMap<String, YahooBatchQuote>,
    quote_error: Option<&'static str>,
    usd: Option<Result<Vec<Fixing>, &'static str>>,
    eur: Option<Result<Vec<Fixing>, &'static str>>,
    refreshing: bool,
    next_quote: Option<Timestamp>,
    next_ptax: Option<Timestamp>,
}

/// The `market.fx_snapshot` service.
pub struct FxService {
    clock: Arc<dyn HostClock>,
    yahoo: Option<Arc<Yahoo>>,
    bcb: Option<Arc<HttpGateway>>,
    cache: Mutex<Cache>,
    progress: watch::Sender<u64>,
}

impl std::fmt::Debug for FxService {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("FxService")
            .field("yahoo", &self.yahoo.is_some())
            .field("bcb", &self.bcb.is_some())
            .finish_non_exhaustive()
    }
}

fn blank(spec: &FxSpec) -> FxRowDto {
    FxRowDto {
        pair: spec.id(),
        base: spec.base.to_owned(),
        quote: spec.quote.to_owned(),
        group: spec.group.to_owned(),
        state: IndexRowState::Unavailable,
        reason: None,
        source: None,
        personal_use: false,
        last: None,
        prev_close: None,
        open: None,
        day_high: None,
        day_low: None,
        year_high: None,
        year_low: None,
        price_at: None,
        ref_date: None,
        known_at: None,
        delay_minutes: None,
    }
}

/// The visible fixings at `as_of`, latest two dates (newest first).
fn visible(fixings: &[Fixing], as_of: Timestamp) -> Vec<Fixing> {
    let mut out: Vec<Fixing> = fixings
        .iter()
        .copied()
        .filter(|f| f.known_at <= as_of)
        .collect();
    out.sort_by(|a, b| b.date.cmp(&a.date).then(b.known_at.cmp(&a.known_at)));
    out.dedup_by_key(|f| f.date);
    out.truncate(2);
    out
}

impl FxService {
    pub(crate) fn new(
        clock: Arc<dyn HostClock>,
        yahoo: Option<Arc<Yahoo>>,
        bcb: Option<Arc<HttpGateway>>,
    ) -> Self {
        Self {
            clock,
            yahoo,
            bcb,
            cache: Mutex::new(Cache::default()),
            progress: watch::channel(0).0,
        }
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Cache> {
        self.cache.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn bump(&self) {
        self.progress.send_modify(|n| *n = n.wrapping_add(1));
    }

    /// Answers `market.fx_snapshot`.
    ///
    /// # Errors
    /// `(INVALID_ARGUMENT, …)` for a bad request.
    pub async fn snapshot(
        self: &Arc<Self>,
        req: FxSnapshotReq,
    ) -> Result<FxSnapshotResp, (&'static str, &'static str)> {
        let as_of = req
            .validate()
            .map_err(|_| (INVALID_ARGUMENT, "unsupported universe or bad as_of"))?;
        let mut progress = self.progress.subscribe();
        if self.maybe_refresh() && self.is_cold() {
            let wait = async {
                while progress.changed().await.is_ok() {
                    if !self.is_cold() {
                        break;
                    }
                }
            };
            let _ = tokio::time::timeout(COLD_WAIT, wait).await;
        }
        let cache = self.lock();
        let rows = FX_DEFAULT
            .iter()
            .map(|spec| self.row(spec, &cache, as_of))
            .collect();
        Ok(FxSnapshotResp {
            universe: UNIVERSE_FX_DEFAULT.to_owned(),
            refreshing: cache.refreshing,
            rows,
        })
    }

    fn is_cold(&self) -> bool {
        let cache = self.lock();
        cache.refreshing
            && cache.quotes.is_empty()
            && cache.quote_error.is_none()
            && (self.yahoo.is_some() || cache.usd.is_none())
    }

    fn maybe_refresh(self: &Arc<Self>) -> bool {
        let now = self.clock.now();
        let (quote, ptax) = {
            let mut cache = self.lock();
            if cache.refreshing {
                return false;
            }
            let due = |next: Option<Timestamp>| next.is_none_or(|n| now >= n);
            let quote = self.yahoo.is_some() && due(cache.next_quote);
            let ptax = self.bcb.is_some() && due(cache.next_ptax);
            if !quote && !ptax {
                return false;
            }
            cache.refreshing = true;
            (quote, ptax)
        };
        let this = Arc::clone(self);
        tokio::spawn(async move {
            if quote {
                this.refresh_quotes().await;
                this.bump();
            }
            if ptax {
                this.refresh_ptax().await;
            }
            this.lock().refreshing = false;
            this.bump();
        });
        true
    }

    async fn refresh_quotes(&self) {
        let Some(yahoo) = &self.yahoo else { return };
        let symbols: Vec<String> = FX_DEFAULT.iter().map(FxSpec::yahoo).collect();
        let refs: Vec<&str> = symbols.iter().map(String::as_str).collect();
        let result = yahoo.fetch_quote_batch(&refs).await;
        let now = self.clock.now();
        let mut cache = self.lock();
        cache.next_quote = Some(now + QUOTE_EVERY);
        match result {
            Ok(quotes) => {
                cache.quote_error = None;
                for q in quotes {
                    cache.quotes.insert(q.symbol.clone(), q);
                }
            }
            Err(e) => {
                let code = provider_error_code(&e);
                tracing::warn!(code, "fx: yahoo quote batch failed");
                cache.quote_error = Some(code);
            }
        }
    }

    async fn refresh_ptax(&self) {
        let Some(gateway) = &self.bcb else { return };
        let now = self.clock.now();
        let bcb = match Bcb::new(Arc::clone(gateway), BcbConfig::default()) {
            Ok(b) => b.with_clock(Arc::new(ProviderClock(Arc::clone(&self.clock)))),
            Err(_) => return,
        };
        let today = jiff::tz::TimeZone::UTC.to_datetime(now).date();
        let start = today.checked_sub(PTAX_DAYS.days()).unwrap_or(today);
        let usd = fetch_ptax(&bcb, SGS_USD, start, today, now).await;
        let eur = fetch_ptax(&bcb, SGS_EUR, start, today, now).await;
        let mut cache = self.lock();
        cache.next_ptax = Some(self.clock.now() + PTAX_EVERY);
        cache.usd = Some(usd);
        cache.eur = Some(eur);
    }

    fn row(&self, spec: &FxSpec, cache: &Cache, as_of: Timestamp) -> FxRowDto {
        let mut dto = blank(spec);
        let quote = self
            .yahoo
            .as_ref()
            .and_then(|_| cache.quotes.get(&spec.yahoo()));
        if let Some(q) = quote {
            if q.known_at <= as_of {
                dto.state = IndexRowState::Live;
                dto.source = Some("yahoo".to_owned());
                dto.personal_use = true;
                dto.last = Some(q.price);
                dto.prev_close = q.prev_close;
                dto.open = q.open;
                dto.day_high = q.day_high;
                dto.day_low = q.day_low;
                dto.year_high = q.year_high;
                dto.year_low = q.year_low;
                dto.price_at = q.price_time.map(rfc3339);
                dto.known_at = Some(rfc3339(q.known_at));
                dto.delay_minutes = q.delay_minutes;
                return dto;
            }
        }
        if self.ptax_row(spec, cache, as_of, &mut dto) {
            return dto;
        }
        dto.reason = Some(
            match (quote, &self.yahoo, cache.quote_error) {
                (Some(_), _, _) => NOT_KNOWN_AS_OF,
                // A fixing exists but was captured after `as_of` (Rule D3): withheld, not missing.
                _ if ptax_withheld(spec, cache, as_of) => NOT_KNOWN_AS_OF,
                (None, None, _) => NO_SOURCE,
                (None, Some(_), Some(code)) => code,
                (None, Some(_), None) if cache.next_quote.is_some() => "NO_DATA",
                (None, Some(_), None) => {
                    dto.state = IndexRowState::Pending;
                    return dto;
                }
            }
            .to_owned(),
        );
        dto
    }

    /// Fills `dto` from PTAX; `false` when the pair has no PTAX value at `as_of`.
    fn ptax_row(&self, spec: &FxSpec, cache: &Cache, as_of: Timestamp, dto: &mut FxRowDto) -> bool {
        let series = |s: &Option<Result<Vec<Fixing>, &'static str>>| match s {
            Some(Ok(f)) => visible(f, as_of),
            _ => Vec::new(),
        };
        let usd = series(&cache.usd);
        let eur = series(&cache.eur);
        let points: Vec<(Date, f64, Timestamp)> = match spec.ptax {
            Ptax::None => return false,
            Ptax::UsdBrl => usd.iter().map(|f| (f.date, f.value, f.known_at)).collect(),
            Ptax::EurBrl => eur.iter().map(|f| (f.date, f.value, f.known_at)).collect(),
            Ptax::EurUsd => eur
                .iter()
                .filter_map(|e| {
                    let u = usd.iter().find(|u| u.date == e.date)?;
                    (u.value > 0.0).then(|| (e.date, e.value / u.value, e.known_at.max(u.known_at)))
                })
                .collect(),
        };
        let Some((date, value, known_at)) = points.first().copied() else {
            return false;
        };
        dto.state = IndexRowState::Eod;
        dto.source = Some("bcb".to_owned());
        dto.personal_use = false;
        dto.last = Some(value);
        dto.prev_close = points.get(1).map(|p| p.1);
        dto.ref_date = Some(date.to_string());
        dto.known_at = Some(rfc3339(known_at));
        true
    }
}

/// The pair has PTAX fixings, all captured after `as_of`.
fn ptax_withheld(spec: &FxSpec, cache: &Cache, as_of: Timestamp) -> bool {
    let after = |s: &Option<Result<Vec<Fixing>, &'static str>>| match s {
        Some(Ok(f)) => !f.is_empty() && f.iter().all(|x| x.known_at > as_of),
        _ => false,
    };
    match spec.ptax {
        Ptax::None => false,
        Ptax::UsdBrl => after(&cache.usd),
        Ptax::EurBrl => after(&cache.eur),
        Ptax::EurUsd => after(&cache.usd) || after(&cache.eur),
    }
}

async fn fetch_ptax(
    bcb: &Bcb,
    id: &str,
    start: Date,
    end: Date,
    now: Timestamp,
) -> Result<Vec<Fixing>, &'static str> {
    let series = SeriesId::new(id).map_err(|_| STORAGE)?;
    let request = ProviderRequest {
        topic: DataHubTopic::MacroPit(series),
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
        .filter(|o| o.value.is_finite() && o.value > 0.0)
        .map(|o| Fixing {
            date: o.observation_date,
            value: o.value,
            known_at: o.known_at,
        })
        .collect())
}
