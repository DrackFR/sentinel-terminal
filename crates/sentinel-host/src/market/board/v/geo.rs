//! `GEO` (PersonalBB `KRNS` / `MAPS` geopolitics, `gdelt_api.py`): geopolitical news
//! flow from GDELT DOC 2.0 (free, keyless) — the latest headlines of a theme (titles and
//! links only, with source country and language), the daily average tone and the share
//! of global coverage over 30 days, and the countries whose media cover it most.
//!
//! Key: a theme of [`THEMES`] or `*` (conflict, military, sanctions and terrorism).
//! Params: `lang` (`ALL` = every language; default English sources).
//!
//! Rule D3: an article is known from the time GDELT saw it; a daily timeline point from
//! the end of its day; a capture after `as_of` is withheld.

use std::collections::BTreeMap;
use std::sync::Arc;

use jiff::{Timestamp, ToSpan};
use sentinel_core::shp1::{BoardReq, BoardResp, TableBuilder, INVALID_ARGUMENT};
use sentinel_providers::official::gdelt::{GdeltArticle, GdeltPoint, GDELT};

use crate::ingest::source::provider_error_code;
use crate::market::board::{fmt_num, missing, param, source_of, BoardResult, BoardService};

/// `(id, label, GDELT query)`.
pub const THEMES: [(&str, &str, &str); 8] = [
    (
        "*",
        "Geopolitical risk",
        "(theme:ARMEDCONFLICT OR theme:MILITARY OR theme:SANCTIONS OR theme:TERROR)",
    ),
    ("CONFLICT", "Armed conflict", "theme:ARMEDCONFLICT"),
    ("MILITARY", "Military", "theme:MILITARY"),
    ("SANCTIONS", "Sanctions", "theme:SANCTIONS"),
    ("TERROR", "Terrorism", "theme:TERROR"),
    ("PROTEST", "Protest and unrest", "theme:PROTEST"),
    ("ELECTION", "Elections", "theme:ELECTION"),
    (
        "TRADE",
        "Trade disputes and tariffs",
        "theme:ECON_TRADE_DISPUTE",
    ),
];
/// Headlines asked.
const ARTICLES: u32 = 75;

/// One theme's raw answer.
#[derive(Debug, Clone, Default)]
pub struct GeoData {
    pub articles: Vec<GdeltArticle>,
    pub tone: Vec<GdeltPoint>,
    pub vol: Vec<GdeltPoint>,
}

fn mean(v: &[f64]) -> Option<f64> {
    (!v.is_empty()).then(|| v.iter().sum::<f64>() / v.len() as f64)
}

impl BoardService {
    pub(crate) async fn geo_board(
        self: &Arc<Self>,
        req: &BoardReq,
        as_of: Timestamp,
    ) -> BoardResult {
        let key = req.key.to_ascii_uppercase();
        let (id, label, base) = THEMES
            .iter()
            .find(|t| t.0 == key)
            .copied()
            .ok_or((INVALID_ARGUMENT, "unknown GEO theme"))?;
        let all_lang = param(req, "lang").as_deref() == Some("ALL");
        let query = if all_lang {
            base.to_owned()
        } else {
            format!("{base} sourcelang:english")
        };
        let mut resp = BoardResp::empty(req, missing(GDELT, false));
        let Some(client) = self.src.v.gdelt.clone() else {
            return Ok(resp);
        };
        let q = query.clone();
        let snap = self
            .v
            .gdelt
            .get(&format!("{id}|{all_lang}"), move || async move {
                let articles = client
                    .articles(&q, "7d", ARTICLES)
                    .await
                    .map_err(|e| provider_error_code(&e))?;
                // The timelines are optional: a refused one leaves its series empty.
                let tone = client.timeline(&q, "tone", "30d").await.unwrap_or_default();
                let vol = client.timeline(&q, "vol", "30d").await.unwrap_or_default();
                Ok(GeoData {
                    articles,
                    tone,
                    vol,
                })
            })
            .await;
        resp.refreshing = snap.refreshing;
        resp.source = source_of(&snap, as_of, GDELT, false);
        let Some((data, _)) = snap.visible(as_of) else {
            return Ok(resp);
        };
        let arts: Vec<&GdeltArticle> = data.articles.iter().filter(|a| a.seen <= as_of).collect();
        let day_done = |p: &&GdeltPoint| p.at.checked_add(24.hours()).is_ok_and(|end| end <= as_of);
        let tone: Vec<&GdeltPoint> = data.tone.iter().filter(day_done).collect();
        let vol: Vec<&GdeltPoint> = data.vol.iter().filter(day_done).collect();
        let last = |s: &[&GdeltPoint], n: usize| -> Vec<f64> {
            s.iter().rev().take(n).map(|p| p.value).collect()
        };
        let all = |s: &[&GdeltPoint]| -> Vec<f64> { s.iter().map(|p| p.value).collect() };
        let mut countries: BTreeMap<&str, usize> = BTreeMap::new();
        for a in &arts {
            if let Some(c) = a.country.as_deref() {
                *countries.entry(c).or_default() += 1;
            }
        }
        let mut top: Vec<(&str, usize)> = countries.into_iter().collect();
        top.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(b.0)));
        let n = &mut resp.notes;
        n.insert("theme".into(), label.into());
        n.insert("query".into(), query.clone());
        n.insert("articles".into(), arts.len().to_string());
        n.insert("tone_7d".into(), fmt_num(mean(&last(&tone, 7)), 2));
        n.insert("tone_30d".into(), fmt_num(mean(&all(&tone)), 2));
        n.insert("volume_7d".into(), fmt_num(mean(&last(&vol, 7)), 4));
        n.insert("volume_30d".into(), fmt_num(mean(&all(&vol)), 4));
        n.insert(
            "top_countries".into(),
            if top.is_empty() {
                "—".into()
            } else {
                top.iter()
                    .take(5)
                    .map(|(c, k)| format!("{c} {k}"))
                    .collect::<Vec<_>>()
                    .join(" · ")
            },
        );
        n.insert(
            "note".into(),
            "tone: GDELT average tone (negative = hostile coverage); volume: % of all monitored articles; headlines link to the publisher".into(),
        );
        resp.tables.push(
            TableBuilder::new("headlines")
                .text(
                    "seen",
                    arts.iter()
                        .map(|a| Some(crate::clock::rfc3339(a.seen)))
                        .collect(),
                )
                .text(
                    "title",
                    arts.iter().map(|a| Some(a.title.clone())).collect(),
                )
                .text("domain", arts.iter().map(|a| a.domain.clone()).collect())
                .text("country", arts.iter().map(|a| a.country.clone()).collect())
                .text(
                    "language",
                    arts.iter().map(|a| a.language.clone()).collect(),
                )
                .text("url", arts.iter().map(|a| Some(a.url.clone())).collect())
                .build(),
        );
        let vol_by: BTreeMap<Timestamp, f64> = vol.iter().map(|p| (p.at, p.value)).collect();
        resp.tables.push(
            TableBuilder::new("timeline")
                .text(
                    "date",
                    tone.iter()
                        .map(|p| {
                            Some(
                                p.at.to_zoned_datetime(jiff::tz::TimeZone::UTC)
                                    .date()
                                    .to_string(),
                            )
                        })
                        .collect(),
                )
                .num("tone", tone.iter().map(|p| Some(p.value)).collect())
                .num(
                    "volume",
                    tone.iter().map(|p| vol_by.get(&p.at).copied()).collect(),
                )
                .build(),
        );
        Ok(resp)
    }
}
