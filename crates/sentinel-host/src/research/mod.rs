//! PersonalBB parity batch W (news signals and research tools), Desktop only, display
//! references in memory (never persisted):
//!
//! | Code | Surface | Module |
//! |---|---|---|
//! | `NSIG` | `market.board` `nsig`: coverage acceleration, multi-source events, themes | [`nsig`] |
//! | `ALRT` | `market.board` `alrt`: new filings of the watch list (SEC EDGAR, CVM IPE) | [`alrt`] |
//! | `AIOD` | `market.board` `aiod`: template-written security summary (no AI) | [`aiod`] |
//! | `BRIEF` | `market.board` `brief`: the day's brief assembled without AI | [`brief`] |
//! | `BI` | `market.board` `bi`: industry research from the public feeds | [`bi`] |
//! | `NASK`, `RPT`, `WATCH`, `IB` | `ai.ask`: the owner's LLM key (BYOK) over the host's own data | [`ai`] |
//!
//! Rule S4: every value is computed here from the services the host already runs (news
//! backlog, Yahoo security news while personal use is on, the WEI/GLCO snapshots, the
//! equity summary, SEC EDGAR and CVM filings). Rule D3: stories and filings known after
//! `as_of` are dropped, and a cached capture after `as_of` is withheld.

pub mod ai;
pub mod aiod;
#[cfg(sentinel_has_global)]
pub mod alrt;
pub mod bi;
pub mod brief;
pub mod nsig;
pub mod signals;

use std::sync::Arc;

use jiff::{SignedDuration, Timestamp};
use sentinel_core::shp1::{
    BoardReq, BoardResp, IndexRowState, MonitorSourceDto, NewsBacklogReq, NewsItemDto,
    NewsSecurityReq, NewsSourceStatusDto, INVALID_ARGUMENT, MAX_NEWS_BACKLOG_LIMIT,
};
use sentinel_providers::personal::yahoo::{Yahoo, YahooIntradayOutput};
use sentinel_providers::HttpGateway;

use crate::clock::{rfc3339, HostClock};
use crate::market::keyed::Keyed;
use crate::vault::VaultHost;
use signals::Story;

/// A board's outcome.
pub(crate) type WResult = Result<BoardResp, (&'static str, &'static str)>;

const RETRY: SignedDuration = SignedDuration::from_secs(60);

/// The services and connectors the batch reads (`None` = not wired, a test).
#[derive(Default)]
pub struct ResearchSources {
    pub(crate) news: Option<Arc<crate::market::news::NewsService>>,
    pub(crate) security_news: Option<Arc<crate::market::news_security::SecurityNewsService>>,
    pub(crate) board: Option<Arc<crate::market::board::BoardService>>,
    pub(crate) equity: Option<Arc<crate::market::equity::EquityService>>,
    pub(crate) wei: Option<Arc<crate::market::MarketService>>,
    pub(crate) glco: Option<Arc<crate::market::MarketService>>,
    /// Yahoo (personal use; `None` while the setting is off).
    pub(crate) yahoo: Option<Arc<Yahoo>>,
    /// SEC EDGAR (submissions, ticker map).
    #[cfg(sentinel_has_global)]
    pub(crate) edgar: Option<crate::ingest::fundamentals::EdgarGateway>,
    /// The LLM providers' gateway (one polite bucket).
    pub(crate) llm: Option<Arc<HttpGateway>>,
}

/// The batch W service.
pub struct ResearchService {
    pub(crate) clock: Arc<dyn HostClock>,
    pub(crate) vault: Arc<VaultHost>,
    pub(crate) src: ResearchSources,
    pub(crate) charts: Arc<Keyed<YahooIntradayOutput>>,
    #[cfg(sentinel_has_global)]
    pub(crate) alrt: alrt::AlrtCaches,
}

impl std::fmt::Debug for ResearchService {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ResearchService")
            .field("news", &self.src.news.is_some())
            .field("yahoo", &self.src.yahoo.is_some())
            .finish_non_exhaustive()
    }
}

impl ResearchService {
    pub(crate) fn new(
        clock: Arc<dyn HostClock>,
        vault: Arc<VaultHost>,
        src: ResearchSources,
    ) -> Self {
        Self {
            charts: Keyed::new(Arc::clone(&clock), SignedDuration::from_hours(1), RETRY, 64),
            #[cfg(sentinel_has_global)]
            alrt: alrt::AlrtCaches::new(&clock),
            clock,
            vault,
            src,
        }
    }

    /// Answers the batch W boards of `market.board`.
    ///
    /// # Errors
    /// `(INVALID_ARGUMENT, …)` for a bad request.
    pub async fn board(self: &Arc<Self>, req: BoardReq) -> WResult {
        let as_of = req
            .validate()
            .map_err(|_| (INVALID_ARGUMENT, "unsupported board, key, params or as_of"))?;
        let resp = match req.board.as_str() {
            "nsig" => self.nsig_board(&req, as_of).await,
            #[cfg(sentinel_has_global)]
            "alrt" => self.alrt_board(&req, as_of).await,
            #[cfg(not(sentinel_has_global))]
            "alrt" => Ok(BoardResp::empty(
                &req,
                unavailable("sec_edgar", false, sentinel_core::shp1::NO_SOURCE),
            )),
            "aiod" => self.aiod_board(&req, as_of).await,
            "brief" => self.brief_board(&req, as_of).await,
            "bi" => self.bi_board(&req, as_of).await,
            _ => Err((INVALID_ARGUMENT, "unsupported board")),
        }?;
        resp.validate().map_err(|_| {
            (
                sentinel_core::shp1::PRODUCER_PARSE,
                "board answer out of bounds",
            )
        })?;
        Ok(resp)
    }

    /// The backlog's stories known at `as_of` and the feeds' status lines.
    pub(crate) async fn backlog(&self, as_of: Timestamp) -> (Vec<Story>, Vec<NewsSourceStatusDto>) {
        let Some(news) = &self.src.news else {
            return (Vec::new(), Vec::new());
        };
        let req = NewsBacklogReq {
            channel: None,
            category: None,
            region: None,
            query: None,
            figis: None,
            limit: MAX_NEWS_BACKLOG_LIMIT,
            as_of: rfc3339(as_of),
        };
        match news.backlog(req).await {
            Ok(r) => (
                r.items.iter().filter_map(|i| story_of(i, as_of)).collect(),
                r.sources,
            ),
            Err(_) => (Vec::new(), Vec::new()),
        }
    }

    /// The Yahoo stories of one ticker (personal use), tagged with `ticker`, and its
    /// source status.
    pub(crate) async fn ticker_news(
        &self,
        ticker: &str,
        as_of: Timestamp,
    ) -> (Vec<Story>, NewsSourceStatusDto) {
        let off = NewsSourceStatusDto {
            provider: "yahoo".into(),
            channel: "security".into(),
            state: "off".into(),
            reason: Some(sentinel_core::shp1::NO_SOURCE.into()),
            personal_use: true,
            last_ok_at: None,
            items: 0,
        };
        let Some(svc) = &self.src.security_news else {
            return (Vec::new(), off);
        };
        let req = NewsSecurityReq {
            symbol: yahoo_symbol(ticker),
            figi: None,
            limit: 40,
            as_of: rfc3339(as_of),
        };
        match svc.security(req).await {
            Ok(r) => {
                let status = r.sources.into_iter().next().unwrap_or(off);
                let stories = r
                    .items
                    .iter()
                    .filter_map(|i| story_of(i, as_of))
                    .map(|mut s| {
                        s.tickers.retain(|t| t != &yahoo_symbol(ticker));
                        s.tickers.insert(0, ticker.to_owned());
                        s
                    })
                    .collect();
                (stories, status)
            }
            Err(_) => (Vec::new(), off),
        }
    }

    /// Daily closes of a Yahoo symbol over two years (personal use), cached an hour.
    pub(crate) async fn daily(
        self: &Arc<Self>,
        symbol: &str,
        as_of: Timestamp,
    ) -> Result<(Vec<(Timestamp, f64)>, Timestamp), &'static str> {
        let Some(yahoo) = self.src.yahoo.clone() else {
            return Err(sentinel_core::shp1::NO_SOURCE);
        };
        let sym = symbol.to_owned();
        let snap = self
            .charts
            .get(symbol, move || async move {
                yahoo
                    .fetch_daily_chart(
                        &sym,
                        sentinel_providers::personal::yahoo::YahooDailyRange::Year2,
                    )
                    .await
                    .map_err(|e| crate::ingest::source::provider_error_code(&e))
            })
            .await;
        match (snap.visible(as_of), &snap.value, snap.error) {
            (Some((out, at)), _, _) => {
                let closes = out
                    .bars
                    .iter()
                    .filter_map(|b| {
                        let t = Timestamp::from_nanosecond(i128::from(b.timestamp_ns)).ok()?;
                        (t <= as_of && b.close.is_finite() && b.close > 0.0).then_some((t, b.close))
                    })
                    .collect();
                Ok((closes, at))
            }
            (None, Some(_), _) => Err(crate::market::NOT_KNOWN_AS_OF),
            (None, None, Some(code)) => Err(code),
            (None, None, None) => Err("PENDING"),
        }
    }
}

/// A backlog / security item as a story (`None` when published after `as_of`).
pub(crate) fn story_of(i: &NewsItemDto, as_of: Timestamp) -> Option<Story> {
    let published = Timestamp::from_nanosecond(i128::from(i.published_ns)).ok()?;
    let received = Timestamp::from_nanosecond(i128::from(i.received_ns)).ok()?;
    if published > as_of || received > as_of {
        return None;
    }
    Some(Story {
        id: i.id.clone(),
        title: i.headline.clone(),
        source: i.source.clone(),
        published,
        url: i.url.clone(),
        tickers: i
            .tickers
            .split(',')
            .map(|t| t.trim().to_ascii_uppercase())
            .filter(|t| !t.is_empty())
            .collect(),
        personal_use: i.personal_use,
    })
}

/// A B3 listing (`PETR4`, `BOVA11`, `PETR4F`).
#[must_use]
pub fn is_b3(t: &str) -> bool {
    let t = t.strip_suffix(".SA").unwrap_or(t);
    let b = t.as_bytes();
    b.len() >= 5
        && b.len() <= 7
        && b[..4].iter().all(u8::is_ascii_uppercase)
        && b[4..].iter().all(|c| c.is_ascii_digit() || *c == b'F')
        && b[4].is_ascii_digit()
}

/// The Yahoo symbol of a terminal ticker (`PETR4` → `PETR4.SA`, `AAPL.US` → `AAPL`).
#[must_use]
pub fn yahoo_symbol(t: &str) -> String {
    let t = t.trim().to_ascii_uppercase();
    if let Some(us) = t.strip_suffix(".US") {
        return us.to_owned();
    }
    if is_b3(&t) && !t.ends_with(".SA") {
        return format!("{t}.SA");
    }
    t
}

/// The terminal ticker of a key or list entry (`PETR4.SA` → `PETR4`, `AAPL.US` → `AAPL`).
#[must_use]
pub fn plain(t: &str) -> String {
    let t = t.trim().to_ascii_uppercase();
    t.strip_suffix(".SA")
        .or_else(|| t.strip_suffix(".US"))
        .unwrap_or(&t)
        .to_owned()
}

/// The `tickers` list parameter (space or comma separated, at most `max`).
pub(crate) fn tickers_param(req: &BoardReq, max: usize) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    if let Some(v) = req.params.get("tickers") {
        for t in v.split([' ', ',']).map(plain).filter(|t| !t.is_empty()) {
            if !out.contains(&t) && out.len() < max {
                out.push(t);
            }
        }
    }
    out
}

/// A parameter (trimmed, upper-cased), or `None`.
pub(crate) fn param(req: &BoardReq, name: &str) -> Option<String> {
    crate::market::board::param(req, name)
}

/// A source block.
pub(crate) fn source(
    state: IndexRowState,
    provider: &str,
    personal_use: bool,
    reason: Option<&str>,
    known_at: Option<Timestamp>,
) -> MonitorSourceDto {
    MonitorSourceDto {
        state,
        reason: reason.map(str::to_owned),
        source: Some(provider.to_owned()),
        personal_use,
        known_at: known_at.map(rfc3339),
        delay_minutes: None,
    }
}

/// An unavailable source block.
pub(crate) fn unavailable(provider: &str, personal_use: bool, reason: &str) -> MonitorSourceDto {
    source(
        IndexRowState::Unavailable,
        provider,
        personal_use,
        Some(reason),
        None,
    )
}

/// Epoch milliseconds of an instant.
pub(crate) fn ms(t: Timestamp) -> Option<f64> {
    Some(t.as_millisecond() as f64)
}

/// A text cell cut to the board bound.
pub(crate) fn cell(s: &str) -> Option<String> {
    let s = s.trim();
    if s.is_empty() {
        return None;
    }
    if s.len() <= 1_000 {
        return Some(s.to_owned());
    }
    let mut end = 1_000;
    while !s.is_char_boundary(end) {
        end -= 1;
    }
    Some(format!("{}…", &s[..end]))
}

/// A note cut to the board bound.
pub(crate) fn note(s: &str) -> String {
    let mut end = s.len().min(500);
    while !s.is_char_boundary(end) {
        end -= 1;
    }
    s[..end].to_owned()
}

/// The line of a feed's status (`fed_press ok (12)`, `yahoo off: NO_SOURCE`).
pub(crate) fn status_line(s: &NewsSourceStatusDto) -> String {
    match &s.reason {
        Some(r) => format!("{} {}: {r}", s.provider, s.state),
        None => format!("{} {} ({})", s.provider, s.state, s.items),
    }
}

/// `+1.23%` / `−0.40%`.
pub(crate) fn pct(x: f64) -> String {
    if x >= 0.0 {
        format!("+{x:.2}%")
    } else {
        format!("−{:.2}%", -x)
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn tickers_and_symbols() {
        use super::*;
        assert!(is_b3("PETR4"));
        assert!(is_b3("BOVA11"));
        assert!(is_b3("PETR4.SA"));
        assert!(!is_b3("AAPL"));
        assert!(!is_b3("BRK-B"));
        assert_eq!(yahoo_symbol("petr4"), "PETR4.SA");
        assert_eq!(yahoo_symbol("AAPL.US"), "AAPL");
        assert_eq!(yahoo_symbol("AAPL"), "AAPL");
        assert_eq!(plain("PETR4.SA"), "PETR4");
        assert_eq!(pct(1.234), "+1.23%");
        assert_eq!(pct(-0.4), "−0.40%");
        assert_eq!(note(&"é".repeat(400)).len(), 500);
    }
}
