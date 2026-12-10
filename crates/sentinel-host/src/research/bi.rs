//! `BI`: industry research from public feeds (PersonalBB `bi.ts` / `bi.py`), by sector.
//! The home (`*`) lists the industries with the backlog stories that match each one's
//! keywords over the last 7 days. An industry (`ENERGY`, `FIN`, …) adds its bellwethers'
//! Yahoo stories (**personal use**), its themes and multi-source events, and the
//! bellwether list (each opens in `DES`/`N`). Only titles, links, outlets and dates are
//! kept. It is not Bloomberg Intelligence's paid research: no analysts, forecasts or
//! scores.
//!
//! Key `*` or an industry code. Params: `days` (1–30, default 7).

use std::sync::Arc;

use jiff::{SignedDuration, Timestamp};
use sentinel_core::shp1::{BoardReq, BoardResp, IndexRowState, TableBuilder, INVALID_ARGUMENT};

use super::nsig::{events_table, stories_table, themes_table};
use super::signals::{events, themes, words, Story};
use super::{cell, ms, note, param, plain, source, status_line, ResearchService, WResult};

/// `(code, name, keywords, bellwethers)`.
pub type Industry = (
    &'static str,
    &'static str,
    &'static [&'static str],
    &'static [&'static str],
);

/// The industry tree (GICS sectors plus macro desks).
pub const INDUSTRIES: [Industry; 13] = [
    (
        "ENERGY",
        "Energy",
        &[
            "oil",
            "crude",
            "opec",
            "petroleum",
            "petróleo",
            "refining",
            "natural gas",
            "lng",
            "energy",
        ],
        &["XOM", "CVX", "PETR4", "PRIO3"],
    ),
    (
        "MAT",
        "Materials",
        &[
            "mining",
            "iron ore",
            "copper",
            "steel",
            "aluminum",
            "lithium",
            "minério",
            "celulose",
            "chemicals",
        ],
        &["VALE3", "FCX", "SUZB3", "GGBR4"],
    ),
    (
        "INDU",
        "Industrials",
        &[
            "aerospace",
            "airline",
            "defense",
            "railroad",
            "logistics",
            "machinery",
            "freight",
        ],
        &["CAT", "BA", "EMBR3", "WEGE3"],
    ),
    (
        "DISC",
        "Consumer discretionary",
        &[
            "retail",
            "automaker",
            "e-commerce",
            "consumer spending",
            "varejo",
            "apparel",
            "travel",
        ],
        &["AMZN", "TSLA", "MGLU3", "LREN3"],
    ),
    (
        "STAP",
        "Consumer staples",
        &[
            "food",
            "beverage",
            "grocery",
            "supermarket",
            "tobacco",
            "household",
        ],
        &["PG", "KO", "ABEV3", "WMT"],
    ),
    (
        "HC",
        "Health care",
        &[
            "drug", "pharma", "biotech", "fda", "hospital", "vaccine", "medical", "saúde",
        ],
        &["LLY", "JNJ", "UNH", "RDOR3"],
    ),
    (
        "FIN",
        "Financials",
        &[
            "bank",
            "banks",
            "lender",
            "credit",
            "insurance",
            "brokerage",
            "banco",
            "capital requirements",
            "deposits",
        ],
        &["JPM", "BAC", "ITUB4", "BBDC4"],
    ),
    (
        "TECH",
        "Information technology",
        &[
            "chip",
            "semiconductor",
            "software",
            "cloud",
            "artificial intelligence",
            "data center",
            "smartphone",
        ],
        &["AAPL", "MSFT", "NVDA", "TOTS3"],
    ),
    (
        "COMM",
        "Communication services",
        &[
            "telecom",
            "streaming",
            "advertising",
            "social media",
            "broadband",
            "5g",
        ],
        &["GOOGL", "META", "VIVT3", "NFLX"],
    ),
    (
        "UTIL",
        "Utilities",
        &[
            "utility",
            "electricity",
            "power grid",
            "renewable",
            "hydro",
            "saneamento",
            "energia elétrica",
        ],
        &["NEE", "DUK", "ELET3", "SBSP3"],
    ),
    (
        "RE",
        "Real estate",
        &[
            "real estate",
            "housing",
            "mortgage",
            "property",
            "reit",
            "imobiliário",
            "construction",
        ],
        &["PLD", "AMT", "CYRE3", "MULT3"],
    ),
    (
        "ECON",
        "Economics & policy",
        &[
            "inflation",
            "interest rate",
            "monetary policy",
            "gdp",
            "employment",
            "payrolls",
            "tariff",
            "fiscal",
            "copom",
            "fomc",
            "selic",
            "juros",
        ],
        &[],
    ),
    (
        "CREDIT",
        "Credit & rates",
        &[
            "bond",
            "treasury",
            "yield",
            "debt",
            "default",
            "spread",
            "rating",
            "debênture",
        ],
        &[],
    ),
];

/// The industry of a code (or an alias).
#[must_use]
pub fn industry(code: &str) -> Option<&'static Industry> {
    let c = code.trim().to_ascii_uppercase();
    let c = match c.as_str() {
        "BANKS" | "BANCOS" | "FINANCIALS" => "FIN",
        "OIL" => "ENERGY",
        "HEALTH" => "HC",
        "TECHNOLOGY" => "TECH",
        "MATERIALS" | "MINING" => "MAT",
        other => other,
    };
    INDUSTRIES.iter().find(|i| i.0 == c)
}

/// The industries a story's title matches (whole words for single-word keywords).
#[must_use]
pub fn industries_of(title: &str) -> Vec<&'static str> {
    let lower = title.to_lowercase();
    let w = words(title);
    INDUSTRIES
        .iter()
        .filter(|(_, _, kws, tickers)| {
            kws.iter().any(|k| {
                if k.contains(' ') {
                    lower.contains(k)
                } else {
                    w.contains(*k) || lower.split(|c: char| !c.is_alphanumeric()).any(|x| x == *k)
                }
            }) || tickers.iter().any(|t| title.contains(t))
        })
        .map(|i| i.0)
        .collect()
}

impl ResearchService {
    pub(crate) async fn bi_board(self: &Arc<Self>, req: &BoardReq, as_of: Timestamp) -> WResult {
        let days: i64 = param(req, "days")
            .and_then(|d| d.parse().ok())
            .unwrap_or(7_i64)
            .clamp(1, 30);
        let since = as_of - SignedDuration::from_hours(24 * days);
        let key = req.key.trim().to_ascii_uppercase();
        let (backlog, status) = self.backlog(as_of).await;
        let recent: Vec<&Story> = backlog.iter().filter(|s| s.published > since).collect();
        let mut resp = BoardResp::empty(
            req,
            source(
                IndexRowState::Live,
                "news",
                false,
                None,
                Some(self.clock.now().min(as_of)),
            ),
        );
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
        resp.notes.insert("window".into(), format!("{days} days"));
        resp.notes.insert(
            "scope".into(),
            "Public feeds only (titles, links, outlets, dates); not Bloomberg Intelligence's paid research.".into(),
        );
        if key == "*" {
            let rows: Vec<(&Industry, Vec<&&Story>)> = INDUSTRIES
                .iter()
                .map(|ind| {
                    let mut m: Vec<&&Story> = recent
                        .iter()
                        .filter(|s| industries_of(&s.title).contains(&ind.0))
                        .collect();
                    m.sort_by_key(|s| std::cmp::Reverse(s.published));
                    (ind, m)
                })
                .collect();
            resp.tables.push(
                TableBuilder::new("industries")
                    .text(
                        "code",
                        rows.iter().map(|r| Some(r.0 .0.to_owned())).collect(),
                    )
                    .text(
                        "name",
                        rows.iter().map(|r| Some(r.0 .1.to_owned())).collect(),
                    )
                    .num(
                        "stories",
                        rows.iter().map(|r| Some(r.1.len() as f64)).collect(),
                    )
                    .text(
                        "latest",
                        rows.iter()
                            .map(|r| r.1.first().and_then(|s| cell(&s.title)))
                            .collect(),
                    )
                    .num(
                        "latest_at",
                        rows.iter()
                            .map(|r| r.1.first().and_then(|s| ms(s.published)))
                            .collect(),
                    )
                    .text(
                        "bellwethers",
                        rows.iter().map(|r| cell(&r.0 .3.join(" "))).collect(),
                    )
                    .build(),
            );
            return Ok(resp);
        }
        let Some(ind) = industry(&key) else {
            return Err((INVALID_ARGUMENT, "unknown industry"));
        };
        let mut stories: Vec<Story> = recent
            .iter()
            .filter(|s| industries_of(&s.title).contains(&ind.0))
            .map(|s| (*s).clone())
            .collect();
        let mut counts = Vec::new();
        let mut personal = false;
        for t in ind.3 {
            let (s, st) = self.ticker_news(t, as_of).await;
            let s: Vec<Story> = s.into_iter().filter(|x| x.published > since).collect();
            personal |= !s.is_empty();
            counts.push((plain(t), s.len(), st.state));
            stories.extend(s);
        }
        resp.source.personal_use = personal;
        resp.notes.insert("industry".into(), ind.1.to_owned());
        stories.sort_by_key(|s| std::cmp::Reverse(s.published));
        let mut seen = std::collections::BTreeSet::new();
        stories.retain(|s| seen.insert(s.id.clone()));
        let list: Vec<&Story> = stories.iter().take(300).collect();
        resp.tables.push(stories_table("news", &list));
        resp.tables.push(themes_table(&themes(&stories, as_of, 20)));
        resp.tables
            .push(events_table("events", &events(&stories, as_of, 2)));
        resp.tables.push(
            TableBuilder::new("companies")
                .text("ticker", counts.iter().map(|c| Some(c.0.clone())).collect())
                .num("stories", counts.iter().map(|c| Some(c.1 as f64)).collect())
                .text("feed", counts.iter().map(|c| Some(c.2.clone())).collect())
                .build(),
        );
        Ok(resp)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn taxonomy_matches_titles() {
        assert_eq!(industries_of("OPEC agrees to cut crude output"), ["ENERGY"]);
        assert!(
            industries_of("Fed holds interest rate steady as inflation cools").contains(&"ECON")
        );
        assert!(industries_of("Banks face new capital requirements").contains(&"FIN"));
        assert!(industries_of("Nothing to see here").is_empty());
        assert_eq!(industry("banks").map(|i| i.0), Some("FIN"));
        assert!(industry("NOPE").is_none());
    }
}
