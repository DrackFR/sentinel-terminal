//! The `N` security news behind the Desktop-only `news.security` op (SPEC-0021
//! Amendment A7): Yahoo's stories about one ticker (**personal use**, only while
//! `personal_use_sources_enabled` is on), polled every 5 min per symbol while a panel
//! asks, in memory only (display references, never persisted).
//!
//! The answer reuses the `news.backlog` schema (`TOP`'s C6 items) so the desktop story
//! pane is shared. Rule D3: an item published after `as_of`, or a snapshot captured after
//! it, is withheld.

use std::sync::Arc;

use jiff::{SignedDuration, Timestamp};
use sentinel_core::shp1::{
    NewsBacklogResp, NewsItemDto, NewsSecurityReq, NewsSourceStatusDto, INVALID_ARGUMENT, NO_SOURCE,
};
use sentinel_providers::personal::yahoo::{Yahoo, YahooNewsItem};

use super::keyed::Keyed;
use super::NOT_KNOWN_AS_OF;
use crate::clock::{rfc3339, HostClock};
use crate::ingest::source::provider_error_code;

const EVERY: SignedDuration = SignedDuration::from_mins(5);
const RETRY: SignedDuration = SignedDuration::from_secs(60);
/// Stories asked per symbol.
const COUNT: u32 = 40;
const YAHOO: &str = "yahoo";
const CHANNEL: &str = "security";

/// The `news.security` service.
pub struct SecurityNewsService {
    yahoo: Option<Arc<Yahoo>>,
    cache: Arc<Keyed<Vec<YahooNewsItem>>>,
}

impl std::fmt::Debug for SecurityNewsService {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SecurityNewsService")
            .field("yahoo", &self.yahoo.is_some())
            .finish_non_exhaustive()
    }
}

fn ns(at: Timestamp) -> i64 {
    i64::try_from(at.as_nanosecond()).unwrap_or(i64::MAX)
}

impl SecurityNewsService {
    /// `yahoo` is `Some` only while personal-use sources are on.
    pub(crate) fn new(clock: Arc<dyn HostClock>, yahoo: Option<Arc<Yahoo>>) -> Self {
        Self {
            cache: Keyed::new(clock, EVERY, RETRY, 64),
            yahoo,
        }
    }

    /// Answers `news.security`.
    ///
    /// # Errors
    /// `(INVALID_ARGUMENT, …)` for a bad request.
    pub async fn security(
        self: &Arc<Self>,
        req: NewsSecurityReq,
    ) -> Result<NewsBacklogResp, (&'static str, &'static str)> {
        let as_of = req
            .validate()
            .map_err(|_| (INVALID_ARGUMENT, "bad symbol, figi, limit or as_of"))?;
        let mut status = NewsSourceStatusDto {
            provider: YAHOO.to_owned(),
            channel: CHANNEL.to_owned(),
            state: "off".to_owned(),
            reason: Some(NO_SOURCE.to_owned()),
            personal_use: true,
            last_ok_at: None,
            items: 0,
        };
        let Some(yahoo) = self.yahoo.clone() else {
            return Ok(NewsBacklogResp {
                refreshing: false,
                sources: vec![status],
                items: Vec::new(),
            });
        };
        let symbol = req.symbol.to_ascii_uppercase();
        let fetch_symbol = symbol.clone();
        let snap = self
            .cache
            .get(&symbol, move || async move {
                yahoo
                    .fetch_news(&fetch_symbol, COUNT)
                    .await
                    .map_err(|e| provider_error_code(&e))
            })
            .await;
        let mut items = Vec::new();
        match (snap.visible(as_of), &snap.value, snap.error) {
            (Some((stories, captured)), _, _) => {
                status.state = "ok".to_owned();
                status.reason = None;
                status.last_ok_at = Some(rfc3339(captured));
                items = stories
                    .iter()
                    .filter(|s| s.published_at <= as_of)
                    .take(req.limit as usize)
                    .map(|s| dto(s, &symbol, req.figi.as_deref(), captured))
                    .collect();
            }
            (None, Some(_), _) => {
                // Captured after the cutoff (a "now" query raced the first fetch): pending,
                // so the panel asks again at its refresh cadence.
                status.state = "pending".to_owned();
                status.reason = Some(NOT_KNOWN_AS_OF.to_owned());
            }
            (None, None, Some(code)) => {
                status.state = "failing".to_owned();
                status.reason = Some(code.to_owned());
            }
            (None, None, None) => {
                status.state = "pending".to_owned();
                status.reason = None;
            }
        }
        status.items = u32::try_from(items.len()).unwrap_or(u32::MAX);
        Ok(NewsBacklogResp {
            refreshing: snap.refreshing,
            sources: vec![status],
            items,
        })
    }
}

fn dto(s: &YahooNewsItem, symbol: &str, figi: Option<&str>, captured: Timestamp) -> NewsItemDto {
    let mut tickers = vec![symbol.to_owned()];
    for t in &s.related {
        let t = t.to_ascii_uppercase();
        if !tickers.contains(&t) && tickers.len() < 16 {
            tickers.push(t);
        }
    }
    NewsItemDto {
        id: format!("yahoo:{}", s.id),
        published_ns: ns(s.published_at),
        received_ns: ns(captured),
        source: s
            .publisher
            .clone()
            .unwrap_or_else(|| "Yahoo Finance".to_owned()),
        source_class: "Wire".to_owned(),
        headline: s.title.clone(),
        summary: None,
        url: Some(s.link.clone()),
        tickers: tickers.join(","),
        figis: figi.unwrap_or_default().to_owned(),
        category: "General".to_owned(),
        region: symbol.ends_with(".SA").then(|| "Brazil".to_owned()),
        sector: None,
        lang: "und".to_owned(),
        severity_hint: None,
        provider: YAHOO.to_owned(),
        version: 1,
        published_basis: "source".to_owned(),
        export_class: "personal_use".to_owned(),
        attribution: None,
        personal_use: true,
    }
}
