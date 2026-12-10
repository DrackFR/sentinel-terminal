//! The `TOP`/`N` (and `CENB` news tabs) headline backlog behind the Desktop-only
//! `news.backlog` op (SPEC-0021 Amendment A4, SPEC-0032 §4.9–§4.10).
//!
//! The SPEC-0032 pipeline runs here: `fetch_poll` (network, through an `HttpGateway`)
//! and `ingest_poll` (identity, de-duplication, versioning) into one in-memory
//! [`NewsState`] and item list (newest 5,000 versions; nothing persisted yet, the
//! storage request X-03 is open). A source is polled when a request arrives and its
//! [`next_due`] instant has passed (15 min for official feeds, with the pipeline's
//! failure backoff), never two polls at a time.
//!
//! Sources: `fed_press` (Enabled) always; `ecb_press`, `bcb_press` and `ibge_news` as
//! **personal use** only while `personal_use_sources_enabled` is on (SPEC-0032
//! Amendment A1). The response lists every source with its state, so the widget can
//! say why a channel is empty.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use jiff::Timestamp;
use sentinel_core::news::{select_backlog, BacklogQuery, NewsCategory, NewsItem, NewsRegion};
use sentinel_core::shp1::{
    NewsBacklogReq, NewsBacklogResp, NewsItemDto, NewsSourceStatusDto, INVALID_ARGUMENT,
};
use sentinel_core::{
    CoreError, EntityNode, EntityResolver, Figi, InstrumentNode, Lei, NewsChannel, ProviderId,
    VendorTickerMapping,
};
use sentinel_providers::news::{
    all_news_sources, fetch_poll, ingest_poll, next_due, NewsSource, NewsState,
};
use sentinel_providers::HttpGateway;
use tokio::sync::watch;

use crate::clock::{rfc3339, HostClock, ProviderClock};

/// Most item versions held in memory.
pub const MAX_NEWS_ITEMS: usize = 5_000;
/// How long a cold request waits for the first poll.
const COLD_WAIT: Duration = Duration::from_secs(6);
/// Reason of a personal-use source while the setting is off.
pub const PERSONAL_USE_OFF: &str = "PERSONAL_USE_OFF";
/// Reason of a source that needs a key or a review (BYOK, `sec_press`).
pub const NOT_ENABLED: &str = "NOT_ENABLED";

/// One runnable source and its gateway.
pub struct NewsRunner {
    /// The source (possibly a personal-use wrapper).
    pub source: Box<dyn NewsSource>,
    /// Its gateway (limiter, breaker).
    pub gateway: Arc<HttpGateway>,
}

#[derive(Debug, Default, Clone)]
struct Health {
    last_ok: Option<Timestamp>,
    failing: Option<String>,
}

#[derive(Default)]
struct Cache {
    state: NewsState,
    items: Vec<NewsItem>,
    health: HashMap<&'static str, Health>,
    refreshing: bool,
}

/// No vendor symbol resolves: the official feeds carry none, and a raw vendor symbol is
/// never emitted (SPEC-0032 §4.6.4).
struct NoSymbols;

impl EntityResolver for NoSymbols {
    fn resolve_vendor_ticker(
        &self,
        _provider: &ProviderId,
        _vendor_symbol: &str,
    ) -> Result<Option<VendorTickerMapping>, CoreError> {
        Ok(None)
    }

    fn instrument(&self, _figi: &Figi) -> Result<Option<InstrumentNode>, CoreError> {
        Ok(None)
    }

    fn entity_by_lei(&self, _lei: &Lei) -> Result<Option<EntityNode>, CoreError> {
        Ok(None)
    }
}

/// The `news.backlog` service.
pub struct NewsService {
    clock: Arc<dyn HostClock>,
    runners: Vec<NewsRunner>,
    personal_use: bool,
    cache: Mutex<Cache>,
    progress: watch::Sender<u64>,
}

impl std::fmt::Debug for NewsService {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("NewsService")
            .field("sources", &self.runners.len())
            .finish_non_exhaustive()
    }
}

fn now_ns(at: Timestamp) -> i64 {
    i64::try_from(at.as_nanosecond()).unwrap_or(i64::MAX)
}

fn category_of(wire: &str) -> Option<NewsCategory> {
    [
        NewsCategory::General,
        NewsCategory::Breaking,
        NewsCategory::Macro,
        NewsCategory::Alerts,
        NewsCategory::Insider,
        NewsCategory::Earnings,
        NewsCategory::Filings,
        NewsCategory::CentralBanks,
        NewsCategory::Crypto,
        NewsCategory::Markets,
        NewsCategory::Companies,
        NewsCategory::Tech,
        NewsCategory::Politics,
        NewsCategory::Regulatory,
    ]
    .into_iter()
    .find(|c| c.as_str().eq_ignore_ascii_case(wire))
}

fn region_of(wire: &str) -> Option<NewsRegion> {
    [
        NewsRegion::Americas,
        NewsRegion::Emea,
        NewsRegion::Apac,
        NewsRegion::Brazil,
        NewsRegion::Global,
    ]
    .into_iter()
    .find(|r| r.as_str().eq_ignore_ascii_case(wire))
}

fn dto(item: &NewsItem) -> NewsItemDto {
    NewsItemDto {
        id: item.id.as_str().to_owned(),
        published_ns: item.published_ns,
        received_ns: item.received_ns,
        source: item.source.clone(),
        source_class: item.source_class.as_str().to_owned(),
        headline: item.headline.clone(),
        summary: item.summary.clone(),
        url: Some(item.url.clone()),
        tickers: item.tickers.join(","),
        figis: item
            .figis
            .iter()
            .map(Figi::as_str)
            .collect::<Vec<_>>()
            .join(","),
        category: item.category.as_str().to_owned(),
        region: item.region.map(|r| r.as_str().to_owned()),
        sector: item.sector.clone(),
        lang: item.lang.as_str().to_owned(),
        severity_hint: item.severity_hint,
        provider: item.provider.as_str().to_owned(),
        version: item.version,
        published_basis: item.published_basis.as_str().to_owned(),
        export_class: item.export_class.as_str().to_owned(),
        attribution: item.attribution.clone(),
        personal_use: item.export_class == sentinel_core::news::NewsExportClass::PersonalUse,
    }
}

impl NewsService {
    pub(crate) fn new(
        clock: Arc<dyn HostClock>,
        runners: Vec<NewsRunner>,
        personal_use: bool,
    ) -> Self {
        Self {
            clock,
            runners,
            personal_use,
            cache: Mutex::new(Cache::default()),
            progress: watch::channel(0).0,
        }
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Cache> {
        self.cache.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Answers `news.backlog`.
    ///
    /// # Errors
    /// `(INVALID_ARGUMENT, …)` for a bad request.
    pub async fn backlog(
        self: &Arc<Self>,
        req: NewsBacklogReq,
    ) -> Result<NewsBacklogResp, (&'static str, &'static str)> {
        let as_of = req
            .validate()
            .map_err(|_| (INVALID_ARGUMENT, "bad news.backlog request"))?;
        let channel = match req
            .channel
            .as_deref()
            .filter(|c| !c.is_empty() && *c != "*")
        {
            Some(c) => Some(NewsChannel::new(c).map_err(|_| (INVALID_ARGUMENT, "bad channel"))?),
            None => None,
        };
        let category = match req.category.as_deref().filter(|c| !c.is_empty()) {
            Some(c) => Some(category_of(c).ok_or((INVALID_ARGUMENT, "bad category"))?),
            None => None,
        };
        let region = match req.region.as_deref().filter(|c| !c.is_empty()) {
            Some(r) => Some(region_of(r).ok_or((INVALID_ARGUMENT, "bad region"))?),
            None => None,
        };
        let coverage = match &req.figis {
            Some(list) => Some(
                list.iter()
                    .map(|f| Figi::parse(f))
                    .collect::<Result<Vec<_>, _>>()
                    .map_err(|_| (INVALID_ARGUMENT, "bad coverage FIGI"))?,
            ),
            None => None,
        };
        let query = BacklogQuery {
            as_of_ns: now_ns(as_of),
            channels: channel.into_iter().collect(),
            category,
            region,
            coverage,
            query: req.query.clone().filter(|q| !q.trim().is_empty()),
            limit: usize::try_from(req.limit).unwrap_or(1),
        };

        let mut progress = self.progress.subscribe();
        let spawned = self.maybe_refresh();
        if spawned && self.is_cold() {
            let wait = async {
                while progress.changed().await.is_ok() {
                    if !self.lock().refreshing {
                        break;
                    }
                }
            };
            let _ = tokio::time::timeout(COLD_WAIT, wait).await;
        }

        let general = NewsChannel::new("general").map_err(|_| (INVALID_ARGUMENT, "bad channel"))?;
        let channels: HashMap<&'static str, NewsChannel> = all_news_sources()
            .iter()
            .filter_map(|s| {
                let d = s.descriptor();
                NewsChannel::new(d.channel).ok().map(|c| (d.id, c))
            })
            .collect();
        let cache = self.lock();
        let channel_of = |p: &ProviderId| {
            channels
                .get(p.as_str())
                .cloned()
                .unwrap_or_else(|| general.clone())
        };
        let items = select_backlog(&cache.items, channel_of, &query)
            .map_err(|_| (INVALID_ARGUMENT, "bad news.backlog request"))?
            .into_iter()
            .map(dto)
            .collect();
        Ok(NewsBacklogResp {
            refreshing: cache.refreshing,
            sources: self.sources(&cache),
            items,
        })
    }

    fn is_cold(&self) -> bool {
        let cache = self.lock();
        cache.refreshing
            && cache.items.is_empty()
            && cache.health.values().all(|h| h.last_ok.is_none())
    }

    fn sources(&self, cache: &Cache) -> Vec<NewsSourceStatusDto> {
        let mut out = Vec::new();
        for source in all_news_sources() {
            let d = source.descriptor();
            let runner = self
                .runners
                .iter()
                .find(|r| r.source.descriptor().id == d.id);
            let items = cache
                .items
                .iter()
                .filter(|i| i.provider.as_str() == d.id)
                .count();
            let (state, reason, personal_use) = match runner {
                Some(r) => {
                    let personal = r.source.descriptor().export_class
                        == sentinel_core::news::NewsExportClass::PersonalUse;
                    let health = cache.health.get(d.id).cloned().unwrap_or_default();
                    match (health.failing, health.last_ok) {
                        (Some(code), _) => ("failing", Some(code), personal),
                        (None, Some(_)) => ("ok", None, personal),
                        (None, None) => ("pending", None, personal),
                    }
                }
                None if d.byok || d.requires_declared_user_agent => {
                    ("off", Some(NOT_ENABLED.to_owned()), false)
                }
                None if !self.personal_use && d.status.is_blocked() => {
                    ("off", Some(PERSONAL_USE_OFF.to_owned()), true)
                }
                None => ("off", Some(NOT_ENABLED.to_owned()), false),
            };
            out.push(NewsSourceStatusDto {
                provider: d.id.to_owned(),
                channel: d.channel.to_owned(),
                state: state.to_owned(),
                reason,
                personal_use,
                last_ok_at: cache.health.get(d.id).and_then(|h| h.last_ok).map(rfc3339),
                items: u32::try_from(items).unwrap_or(u32::MAX),
            });
        }
        out
    }

    /// Indices of the runners whose poll is due.
    fn due(&self, cache: &Cache, now: i64) -> Vec<usize> {
        self.runners
            .iter()
            .enumerate()
            .filter(|(_, r)| {
                let d = r.source.descriptor();
                let Ok(pid) = d.provider_id() else {
                    return false;
                };
                match cache.state.cursor(&pid, 0) {
                    Some(c) if c.last_attempt_ns.is_some() => {
                        next_due(c, d.poll_interval, d.min_interval, now) <= now
                    }
                    _ => true,
                }
            })
            .map(|(i, _)| i)
            .collect()
    }

    fn maybe_refresh(self: &Arc<Self>) -> bool {
        let now = now_ns(self.clock.now());
        let due = {
            let mut cache = self.lock();
            if cache.refreshing {
                return false;
            }
            let due = self.due(&cache, now);
            if due.is_empty() {
                return false;
            }
            cache.refreshing = true;
            due
        };
        let this = Arc::clone(self);
        tokio::spawn(async move {
            this.poll(&due).await;
            this.lock().refreshing = false;
            this.progress.send_modify(|n| *n = n.wrapping_add(1));
        });
        true
    }

    async fn poll(&self, due: &[usize]) {
        let clock = ProviderClock(Arc::clone(&self.clock));
        for &i in due {
            let Some(runner) = self.runners.get(i) else {
                continue;
            };
            let id = runner.source.descriptor().id;
            let fetched = fetch_poll(runner.source.as_ref(), &runner.gateway, &clock).await;
            let mut cache = self.lock();
            let result = ingest_poll(
                runner.source.as_ref(),
                fetched,
                &NoSymbols,
                &mut cache.state,
            );
            let now = self.clock.now();
            match result {
                Ok((frame, _stats)) => {
                    cache.items.extend(frame.items);
                    let health = cache.health.entry(id).or_default();
                    health.last_ok = Some(now);
                    health.failing = None;
                }
                Err(e) => {
                    let code = e.to_string();
                    tracing::warn!(provider = id, "news poll failed");
                    cache.health.entry(id).or_default().failing =
                        Some(short_code(&code).to_owned());
                }
            }
            if cache.items.len() > MAX_NEWS_ITEMS {
                cache
                    .items
                    .sort_by_key(|i| std::cmp::Reverse(i.received_ns));
                cache.items.truncate(MAX_NEWS_ITEMS);
            }
            drop(cache);
            self.progress.send_modify(|n| *n = n.wrapping_add(1));
        }
    }
}

/// A stable short failure code for the UI (never the error text, which may echo URLs).
fn short_code(text: &str) -> &'static str {
    let t = text.to_ascii_lowercase();
    if t.contains("rate") || t.contains("429") || t.contains("throttl") {
        sentinel_core::shp1::RATE_LIMITED
    } else if t.contains("blocked") {
        NOT_ENABLED
    } else {
        sentinel_core::shp1::UPSTREAM
    }
}
