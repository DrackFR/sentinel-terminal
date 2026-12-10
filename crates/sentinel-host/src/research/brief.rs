//! `BRIEF`: the day's brief (PersonalBB `brief.ts`), assembled **without AI** from what
//! the terminal already collects: Need to know (multi-source events, else the latest
//! stories), Americas / Europe-EMEA / Asia-Pacific (the WEI index snapshot), Commodities
//! & FX (the GLCO snapshot), Central banks (the backlog's central-bank feeds), Companies
//! (the watch list's latest stories, personal use) and Themes. Each paragraph starts with
//! a short lead-in; a story row links to its source.
//!
//! Key `*`. Params: `tickers` (watch list, up to 8), `hours` (news window, 6–72, default 24).

use std::sync::Arc;

use jiff::{SignedDuration, Timestamp};
use sentinel_core::shp1::{
    BoardReq, BoardResp, IndexRowState, IndexSnapshotReq, TableBuilder, UNIVERSE_GLCO_DEFAULT,
    UNIVERSE_WEI_CASH,
};

use super::signals::{events, themes, Story};
use super::{cell, note, param, pct, source, status_line, tickers_param, ResearchService, WResult};
use crate::clock::rfc3339;
use crate::market::catalog::{IndexSpec, Region, GLCO_DEFAULT, WEI_CASH};

/// One paragraph of the brief.
#[derive(Debug, Clone, PartialEq)]
pub struct Para {
    pub section: &'static str,
    pub lead: String,
    pub text: String,
    pub url: Option<String>,
    pub personal_use: bool,
}

fn story_para(section: &'static str, s: &Story) -> Para {
    Para {
        section,
        lead: s.source.clone(),
        text: s.title.clone(),
        url: s.url.clone(),
        personal_use: s.personal_use,
    }
}

impl ResearchService {
    /// `(name, region, change %, last)` of a snapshot's live rows.
    async fn moves(&self, glco: bool, as_of: Timestamp) -> Vec<(&'static str, Region, f64, f64)> {
        let (svc, universe, catalog): (_, _, &[IndexSpec]) = if glco {
            (&self.src.glco, UNIVERSE_GLCO_DEFAULT, &GLCO_DEFAULT)
        } else {
            (&self.src.wei, UNIVERSE_WEI_CASH, &WEI_CASH)
        };
        let Some(svc) = svc else {
            return Vec::new();
        };
        let Ok(resp) = svc
            .snapshot(IndexSnapshotReq {
                universe: universe.to_owned(),
                as_of: rfc3339(as_of),
            })
            .await
        else {
            return Vec::new();
        };
        resp.rows
            .iter()
            .filter_map(|r| {
                let spec = catalog.iter().find(|s| s.id == r.index_id)?;
                let last = r.last?;
                let prev = r.prev_close.filter(|p| *p > 0.0)?;
                Some((spec.name, spec.region, (last / prev - 1.0) * 100.0, last))
            })
            .collect()
    }

    pub(crate) async fn brief_board(self: &Arc<Self>, req: &BoardReq, as_of: Timestamp) -> WResult {
        let hours: i64 = param(req, "hours")
            .and_then(|h| h.parse().ok())
            .unwrap_or(24_i64)
            .clamp(6, 72);
        let since = as_of - SignedDuration::from_hours(hours);
        let tickers = tickers_param(req, 8);
        let (backlog, status) = self.backlog(as_of).await;
        let mut company: Vec<Story> = Vec::new();
        for t in &tickers {
            let (s, _) = self.ticker_news(t, as_of).await;
            company.extend(s);
        }
        let mut paras: Vec<Para> = Vec::new();
        let mut all: Vec<Story> = backlog.clone();
        all.extend(company.iter().cloned());
        let ev = events(&all, as_of, 2);
        if ev.is_empty() {
            let mut latest: Vec<&Story> = all.iter().filter(|s| s.published > since).collect();
            latest.sort_by_key(|s| std::cmp::Reverse(s.published));
            paras.extend(latest.iter().take(5).map(|s| story_para("Need to know", s)));
        } else {
            paras.extend(ev.iter().take(5).map(|e| Para {
                section: "Need to know",
                lead: format!("{} outlets", e.sources.len()),
                text: e.title.clone(),
                url: e.url.clone(),
                personal_use: e.personal_use,
            }));
        }
        let wei = self.moves(false, as_of).await;
        let mut personal = false;
        for (region, section) in [
            (Region::Americas, "Americas"),
            (Region::Emea, "Europe / EMEA"),
            (Region::Apac, "Asia-Pacific"),
        ] {
            let mut rows: Vec<_> = wei.iter().filter(|r| r.1 == region).collect();
            if rows.is_empty() {
                continue;
            }
            personal = true;
            rows.sort_by(|a, b| b.2.abs().total_cmp(&a.2.abs()));
            let lead = rows[0];
            let rest: Vec<String> = rows
                .iter()
                .take(5)
                .map(|r| format!("{} {} at {:.2}", r.0, pct(r.2), r.3))
                .collect();
            paras.push(Para {
                section,
                lead: format!("{} {}", lead.0, pct(lead.2)),
                text: format!("{}.", rest.join("; ")),
                url: None,
                personal_use: true,
            });
        }
        let glco = self.moves(true, as_of).await;
        if !glco.is_empty() {
            let mut rows = glco.clone();
            rows.sort_by(|a, b| b.2.abs().total_cmp(&a.2.abs()));
            let text: Vec<String> = rows
                .iter()
                .take(6)
                .map(|r| format!("{} {} at {:.2}", r.0, pct(r.2), r.3))
                .collect();
            paras.push(Para {
                section: "Commodities & FX",
                lead: format!("{} {}", rows[0].0, pct(rows[0].2)),
                text: format!("{}.", text.join("; ")),
                url: None,
                personal_use: true,
            });
        }
        let mut cb: Vec<&Story> = backlog.iter().filter(|s| s.published > since).collect();
        cb.sort_by_key(|s| std::cmp::Reverse(s.published));
        paras.extend(cb.iter().take(5).map(|s| story_para("Central banks", s)));
        for t in &tickers {
            if let Some(s) = company
                .iter()
                .filter(|s| s.published > since && s.tickers.first() == Some(t))
                .max_by_key(|s| s.published)
            {
                let mut p = story_para("Companies", s);
                p.lead = format!("{t} · {}", s.source);
                paras.push(p);
            }
        }
        let th = themes(&all, as_of, 6);
        if !th.is_empty() {
            paras.push(Para {
                section: "Themes",
                lead: th[0].term.clone(),
                text: format!(
                    "Repeated in this week's titles: {}.",
                    th.iter()
                        .map(|t| format!("{} ({})", t.term, t.recent))
                        .collect::<Vec<_>>()
                        .join(", ")
                ),
                url: None,
                personal_use: false,
            });
        }
        let edition = as_of.to_zoned_datetime(jiff::tz::TimeZone::UTC).date();
        let mut resp = BoardResp::empty(
            req,
            source(
                if paras.is_empty() {
                    IndexRowState::Pending
                } else {
                    IndexRowState::Live
                },
                "brief",
                personal || company.iter().any(|s| s.personal_use),
                None,
                Some(self.clock.now().min(as_of)),
            ),
        );
        resp.notes.insert("edition".into(), edition.to_string());
        resp.notes.insert("window".into(), format!("{hours} h"));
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
            "Assembled without AI from the news backlog, the WEI/GLCO snapshots and the watch list's stories.".into(),
        );
        resp.notes.insert(
            "agenda".into(),
            "The day's economic calendar is in ECO.".into(),
        );
        resp.tables.push(
            TableBuilder::new("brief")
                .num("order", (1..=paras.len()).map(|n| Some(n as f64)).collect())
                .text(
                    "section",
                    paras.iter().map(|p| Some(p.section.to_owned())).collect(),
                )
                .text("lead", paras.iter().map(|p| cell(&p.lead)).collect())
                .text("text", paras.iter().map(|p| cell(&p.text)).collect())
                .text("url", paras.iter().map(|p| p.url.clone()).collect())
                .text(
                    "personal_use",
                    paras
                        .iter()
                        .map(|p| Some(if p.personal_use { "yes" } else { "" }.to_owned()))
                        .collect(),
                )
                .build(),
        );
        Ok(resp)
    }
}
