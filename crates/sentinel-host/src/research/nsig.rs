//! `NSIG`: news signals (PersonalBB `nsig.ts` / `newssignals.py`).
//!
//! Key `*` = the whole feed: the watch-list tickers (`tickers`, up to 12) ranked by
//! coverage acceleration, multi-source events and repeated themes over the news backlog
//! plus each ticker's Yahoo stories (personal use). Key `TICKER` = one security: the
//! 6 / 12 / 24 h windows, 48 hourly counts against the usual profile, its events, themes
//! and stories. Params: `window` (`6` | `12` | `24`, default 24), `min_sources` (2–5,
//! default 3), `tickers`.

use std::sync::Arc;

use jiff::Timestamp;
use sentinel_core::shp1::{BoardReq, BoardResp, IndexRowState, TableBuilder};

use super::signals::{acceleration, events, hourly, themes, Event, Story, Theme};
use super::{
    cell, ms, note, param, plain, source, status_line, tickers_param, ResearchService, WResult,
};

/// Tickers of one ranking.
pub const MAX_TICKERS: usize = 12;

pub(crate) fn events_table(name: &str, ev: &[Event]) -> sentinel_core::shp1::BoardTableDto {
    TableBuilder::new(name)
        .text("title", ev.iter().map(|e| cell(&e.title)).collect())
        .num(
            "outlets",
            ev.iter().map(|e| Some(e.sources.len() as f64)).collect(),
        )
        .text(
            "sources",
            ev.iter().map(|e| cell(&e.sources.join(", "))).collect(),
        )
        .num(
            "stories",
            ev.iter().map(|e| Some(e.stories as f64)).collect(),
        )
        .num("first", ev.iter().map(|e| ms(e.first)).collect())
        .num("last", ev.iter().map(|e| ms(e.last)).collect())
        .text(
            "tickers",
            ev.iter().map(|e| cell(&e.tickers.join(" "))).collect(),
        )
        .text("url", ev.iter().map(|e| e.url.clone()).collect())
        .text(
            "personal_use",
            ev.iter()
                .map(|e| Some(if e.personal_use { "yes" } else { "" }.to_owned()))
                .collect(),
        )
        .build()
}

pub(crate) fn themes_table(t: &[Theme]) -> sentinel_core::shp1::BoardTableDto {
    TableBuilder::new("themes")
        .text("term", t.iter().map(|t| Some(t.term.clone())).collect())
        .num("recent", t.iter().map(|t| Some(t.recent as f64)).collect())
        .num("prior", t.iter().map(|t| Some(t.prior as f64)).collect())
        .num("ratio", t.iter().map(|t| Some(t.ratio)).collect())
        .build()
}

pub(crate) fn stories_table(name: &str, s: &[&Story]) -> sentinel_core::shp1::BoardTableDto {
    TableBuilder::new(name)
        .num("published", s.iter().map(|s| ms(s.published)).collect())
        .text("source", s.iter().map(|s| cell(&s.source)).collect())
        .text("title", s.iter().map(|s| cell(&s.title)).collect())
        .text(
            "tickers",
            s.iter().map(|s| cell(&s.tickers.join(" "))).collect(),
        )
        .text("url", s.iter().map(|s| s.url.clone()).collect())
        .text(
            "personal_use",
            s.iter()
                .map(|s| Some(if s.personal_use { "yes" } else { "" }.to_owned()))
                .collect(),
        )
        .build()
}

fn times_of(stories: &[Story], ticker: &str) -> Vec<Timestamp> {
    let mut seen = std::collections::BTreeSet::new();
    stories
        .iter()
        .filter(|s| s.tickers.iter().any(|t| plain(t) == ticker))
        .filter(|s| seen.insert(s.id.as_str()))
        .map(|s| s.published)
        .collect()
}

impl ResearchService {
    pub(crate) async fn nsig_board(self: &Arc<Self>, req: &BoardReq, as_of: Timestamp) -> WResult {
        let window: i64 = match param(req, "window").as_deref() {
            Some("6" | "6H") => 6,
            Some("12" | "12H") => 12,
            _ => 24,
        };
        let min_sources: usize = param(req, "min_sources")
            .and_then(|v| v.trim_start_matches('S').parse().ok())
            .unwrap_or(3_usize)
            .clamp(2, 5);
        let key = req.key.trim().to_ascii_uppercase();
        let single = (key != "*").then(|| plain(&key));
        let tickers = match &single {
            Some(t) => vec![t.clone()],
            None => tickers_param(req, MAX_TICKERS),
        };
        let (mut stories, mut status) = self.backlog(as_of).await;
        let mut personal = false;
        for t in &tickers {
            let (s, st) = self.ticker_news(t, as_of).await;
            personal |= !s.is_empty();
            stories.extend(s);
            status.push(st);
        }
        let mut resp = BoardResp::empty(
            req,
            source(
                if stories.is_empty() {
                    IndexRowState::Pending
                } else {
                    IndexRowState::Live
                },
                "news",
                personal,
                None,
                Some(self.clock.now().min(as_of)),
            ),
        );
        resp.notes.insert("window".into(), format!("{window} h"));
        resp.notes
            .insert("min_sources".into(), min_sources.to_string());
        resp.notes
            .insert("stories".into(), stories.len().to_string());
        resp.notes.insert(
            "feeds".into(),
            note(
                &status
                    .iter()
                    .map(status_line)
                    .collect::<Vec<_>>()
                    .join(" · "),
            ),
        );
        resp.notes.insert(
            "method".into(),
            "z = (R − μ) / max(σ, √μ, 1) against the same window on the 28 previous days; signal at z ≥ 2 and R ≥ 3; under 14 covered windows = n/a. Co-occurrence, not causation.".into(),
        );
        let now = as_of;
        if let Some(t) = &single {
            let times = times_of(&stories, t);
            let w: Vec<_> = [6, 12, 24]
                .iter()
                .map(|h| acceleration(&times, now, *h))
                .collect();
            resp.tables.push(
                TableBuilder::new("windows")
                    .text(
                        "window",
                        w.iter()
                            .map(|a| Some(format!("{} h", a.window_h)))
                            .collect(),
                    )
                    .num("count", w.iter().map(|a| Some(a.count as f64)).collect())
                    .num("mean", w.iter().map(|a| a.mean).collect())
                    .num("sd", w.iter().map(|a| a.sd).collect())
                    .num("z", w.iter().map(|a| a.z).collect())
                    .num(
                        "covered",
                        w.iter().map(|a| Some(a.covered as f64)).collect(),
                    )
                    .text(
                        "status",
                        w.iter().map(|a| Some(a.status().to_owned())).collect(),
                    )
                    .text(
                        "signal",
                        w.iter()
                            .map(|a| Some(if a.signal { "accelerating" } else { "" }.to_owned()))
                            .collect(),
                    )
                    .build(),
            );
            let h = hourly(&times, now, 48);
            resp.tables.push(
                TableBuilder::new("hourly")
                    .num("hour", h.iter().map(|(t, _, _)| ms(*t)).collect())
                    .num("count", h.iter().map(|(_, c, _)| Some(*c as f64)).collect())
                    .num("usual", h.iter().map(|(_, _, u)| *u).collect())
                    .build(),
            );
            let mine: Vec<Story> = stories
                .iter()
                .filter(|s| s.tickers.iter().any(|x| plain(x) == *t))
                .cloned()
                .collect();
            resp.tables
                .push(events_table("events", &events(&mine, now, min_sources)));
            resp.tables.push(themes_table(&themes(&mine, now, 20)));
            let mut list: Vec<&Story> = mine.iter().collect();
            list.sort_by_key(|s| std::cmp::Reverse(s.published));
            list.truncate(200);
            resp.tables.push(stories_table("stories", &list));
            let a24 = &w[2];
            resp.notes.insert(
                "signal".into(),
                match a24.z {
                    Some(z) if a24.signal => format!("{t}: accelerating (24 h z {z:.1})"),
                    Some(z) => format!("{t}: no acceleration (24 h z {z:.1})"),
                    None => format!("{t}: n/a — {} covered windows of 14 needed", a24.covered),
                },
            );
            return Ok(resp);
        }
        let mut rank: Vec<(String, super::signals::Accel, Option<String>)> = tickers
            .iter()
            .map(|t| {
                let times = times_of(&stories, t);
                let latest = stories
                    .iter()
                    .filter(|s| s.tickers.iter().any(|x| plain(x) == *t))
                    .max_by_key(|s| s.published)
                    .map(|s| s.title.clone());
                (t.clone(), acceleration(&times, now, window), latest)
            })
            .collect();
        rank.sort_by(|a, b| match (a.1.z, b.1.z) {
            (Some(x), Some(y)) => y.total_cmp(&x),
            (Some(_), None) => std::cmp::Ordering::Less,
            (None, Some(_)) => std::cmp::Ordering::Greater,
            (None, None) => b.1.count.cmp(&a.1.count),
        });
        resp.tables.push(
            TableBuilder::new("rank")
                .text("ticker", rank.iter().map(|r| Some(r.0.clone())).collect())
                .num(
                    "count",
                    rank.iter().map(|r| Some(r.1.count as f64)).collect(),
                )
                .num("mean", rank.iter().map(|r| r.1.mean).collect())
                .num("z", rank.iter().map(|r| r.1.z).collect())
                .num(
                    "covered",
                    rank.iter().map(|r| Some(r.1.covered as f64)).collect(),
                )
                .text(
                    "status",
                    rank.iter().map(|r| Some(r.1.status().to_owned())).collect(),
                )
                .text(
                    "signal",
                    rank.iter()
                        .map(|r| Some(if r.1.signal { "accelerating" } else { "" }.to_owned()))
                        .collect(),
                )
                .text(
                    "latest",
                    rank.iter().map(|r| r.2.as_deref().and_then(cell)).collect(),
                )
                .build(),
        );
        resp.tables
            .push(events_table("events", &events(&stories, now, min_sources)));
        resp.tables.push(themes_table(&themes(&stories, now, 30)));
        if tickers.is_empty() {
            resp.notes.insert(
                "tickers".into(),
                "No watch-list tickers: add `tickers` for the acceleration ranking.".into(),
            );
        }
        Ok(resp)
    }
}
