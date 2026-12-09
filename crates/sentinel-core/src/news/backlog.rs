//! Pure backlog selection with a mandatory `as_of` cut (SPEC-0032 §4.10).
//!
//! The semantics of SPEC-0021's `news.backlog` dataset, for whichever endpoint
//! serves it (X-06).

use std::collections::{BTreeSet, HashMap};

use crate::datahub::NewsChannel;
use crate::entity::Figi;
use crate::error::CoreError;
use crate::provider::ProviderId;

use super::fold::{fold_for_search, fold_into};
use super::frame::frame_order;
use super::item::{NewsCategory, NewsItem, NewsRegion};

/// Largest accepted `limit`.
pub const BACKLOG_MAX_LIMIT: usize = 500;

/// One backlog request.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BacklogQuery {
    /// Mandatory cut (D3 analogue): only versions with `received_ns <= as_of_ns`.
    pub as_of_ns: i64,
    /// Channels to include; empty = all.
    pub channels: Vec<NewsChannel>,
    /// Category filter.
    pub category: Option<NewsCategory>,
    /// Region filter.
    pub region: Option<NewsRegion>,
    /// Caller-supplied FIGI set (linked security, watchlist, portfolio).
    pub coverage: Option<Vec<Figi>>,
    /// Folded substring over the headline and the tickers; empty = no filter.
    pub query: Option<String>,
    /// `1..=500`.
    pub limit: usize,
}

/// Selects the backlog:
///
/// 1. keep versions with `received_ns <= as_of_ns`, and per `id` the highest such version;
/// 2. apply the channel, category, region, coverage and folded `query` filters;
/// 3. order `(published_ns desc, id asc)` and truncate to `limit`.
///
/// `limit` outside `1..=500` → `CoreError::InvalidPayload("limit")`.
pub fn select_backlog<'a>(
    rows: &'a [NewsItem],
    channel_of: impl Fn(&ProviderId) -> NewsChannel,
    q: &BacklogQuery,
) -> Result<Vec<&'a NewsItem>, CoreError> {
    if q.limit == 0 || q.limit > BACKLOG_MAX_LIMIT {
        return Err(CoreError::InvalidPayload("limit".into()));
    }
    let mut latest: HashMap<&str, &'a NewsItem> = HashMap::new();
    for row in rows.iter().filter(|r| r.received_ns <= q.as_of_ns) {
        latest
            .entry(row.id.as_str())
            .and_modify(|cur| {
                if row.version > cur.version {
                    *cur = row;
                }
            })
            .or_insert(row);
    }
    let channels: BTreeSet<&NewsChannel> = q.channels.iter().collect();
    let coverage: Option<BTreeSet<&Figi>> = q.coverage.as_ref().map(|c| c.iter().collect());
    let needle = q
        .query
        .as_deref()
        .map(fold_for_search)
        .filter(|n| !n.is_empty());
    let mut scratch = String::new();
    let mut out: Vec<&'a NewsItem> = latest
        .into_values()
        .filter(|item| {
            if !channels.is_empty() && !channels.contains(&channel_of(&item.provider)) {
                return false;
            }
            if q.category.is_some_and(|c| c != item.category) {
                return false;
            }
            if q.region.is_some() && q.region != item.region {
                return false;
            }
            if let Some(set) = &coverage {
                if !item.figis.iter().any(|f| set.contains(f)) {
                    return false;
                }
            }
            if let Some(needle) = &needle {
                let mut hit = {
                    fold_into(&item.headline, &mut scratch);
                    scratch.contains(needle.as_str())
                };
                for ticker in &item.tickers {
                    if hit {
                        break;
                    }
                    fold_into(ticker, &mut scratch);
                    hit = scratch.contains(needle.as_str());
                }
                if !hit {
                    return false;
                }
            }
            true
        })
        .collect();
    out.sort_by(|a, b| frame_order(a, b));
    out.truncate(q.limit);
    Ok(out)
}
