//! `FEDS`: Fed sentiment tracker (PersonalBB `fedsent.py`): the latest monetary-policy
//! releases, minutes, speeches and testimony of the Federal Reserve Board (official
//! feeds), each scored with the transparent lexicon of `sentinel_core::fedtone`
//! (−1 dovish … +1 hawkish, net per 1,000 words, matched cues, topics), and the index:
//! the rolling mean over `window` days of the documents with at least `min_hits` cues.
//!
//! Key: `ALL`, `STATEMENTS`, `MINUTES`, `SPEECHES`, `TESTIMONY`. Params: `docs` (10–60,
//! default 30), `window` (days, default 90), `min_hits` (default 3). A document is known
//! from its feed publication instant (Rule D3); a text not read yet scores `—` and counts
//! as pending.

use std::sync::Arc;

use jiff::{SignedDuration, Timestamp};
use sentinel_core::fedtone::{read, LEXICON_VERSION};
use sentinel_core::shp1::{BoardReq, BoardResp, TableBuilder, INVALID_ARGUMENT};
use sentinel_providers::official::fed_feeds::{FedItem, FED_BOARD, FED_KINDS};

use crate::ingest::source::provider_error_code;
use crate::market::board::n::Agg;
use crate::market::board::{fmt_num, missing, param, BoardResult, BoardService};
use crate::market::keyed::Snap;

/// A scored document.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct DocScore {
    pub score: Option<f64>,
    pub net: Option<f64>,
    pub hawk: f64,
    pub dove: f64,
    pub words: usize,
    pub hits: usize,
    pub cues: Vec<String>,
    pub topics: Vec<(String, f64)>,
}

/// Scores a document's text.
#[must_use]
pub fn score_text(text: &str) -> DocScore {
    let t = read(text);
    DocScore {
        score: t.score(),
        net: t.net_per_1000(),
        hawk: t.hawk,
        dove: t.dove,
        words: t.words,
        hits: t.cues.len(),
        cues: t.top_cues(4),
        topics: t
            .topics()
            .into_iter()
            .map(|(k, v)| (k.to_owned(), v))
            .collect(),
    }
}

/// Rolling mean of `(time, score)` points over `window` (each point with the mean of the
/// points in `(t − window, t]`), ascending.
#[must_use]
pub fn rolling(points: &[(Timestamp, f64)], window: SignedDuration) -> Vec<(Timestamp, f64, f64)> {
    let mut p = points.to_vec();
    p.sort_by_key(|x| x.0);
    p.iter()
        .map(|(t, v)| {
            let from = *t - window;
            let w: Vec<f64> = p
                .iter()
                .filter(|(x, _)| *x > from && x <= t)
                .map(|(_, s)| *s)
                .collect();
            (*t, *v, w.iter().sum::<f64>() / w.len().max(1) as f64)
        })
        .collect()
}

impl BoardService {
    async fn t_fed_list(self: &Arc<Self>) -> Snap<Vec<FedItem>> {
        let src = self.src.t.fed.clone();
        self.t
            .fed_list
            .get("list", move || async move {
                let Some(fed) = src else {
                    return Err(sentinel_core::shp1::NO_SOURCE);
                };
                let mut all = Vec::new();
                let mut last_err = None;
                for (file, kind) in FED_KINDS {
                    match fed.feed(file, kind).await {
                        Ok(items) => all.extend(items),
                        Err(e) => last_err = Some(provider_error_code(&e)),
                    }
                }
                if all.is_empty() {
                    return Err(last_err.unwrap_or("NO_DATA"));
                }
                all.sort_by_key(|x| std::cmp::Reverse(x.published));
                Ok(all)
            })
            .await
    }

    pub(crate) async fn feds_board(
        self: &Arc<Self>,
        req: &BoardReq,
        as_of: Timestamp,
    ) -> BoardResult {
        let filter: Option<&str> = match req.key.to_ascii_uppercase().as_str() {
            "*" | "ALL" => None,
            "STATEMENTS" | "STATEMENT" => Some("statement"),
            "MINUTES" => Some("minutes"),
            "SPEECHES" | "SPEECH" => Some("speech"),
            "TESTIMONY" => Some("testimony"),
            _ => {
                return Err((
                    INVALID_ARGUMENT,
                    "key is ALL, STATEMENTS, MINUTES, SPEECHES or TESTIMONY",
                ))
            }
        };
        let n: usize = param(req, "docs")
            .and_then(|d| d.parse().ok())
            .unwrap_or(30)
            .clamp(10, 60);
        let window_days: i64 = param(req, "window")
            .and_then(|d| d.parse().ok())
            .unwrap_or(90)
            .clamp(7, 730);
        let min_hits: usize = param(req, "min_hits")
            .and_then(|d| d.parse().ok())
            .unwrap_or(3)
            .clamp(1, 20);
        let mut resp = BoardResp::empty(req, missing(FED_BOARD, false));
        let Some(fed) = self.src.t.fed.clone() else {
            return Ok(resp);
        };
        let mut agg = Agg::default();
        let list = self.t_fed_list().await;
        let items: Vec<FedItem> = agg
            .add(&list, as_of)
            .map(|v| {
                v.iter()
                    .filter(|i| i.published <= as_of && filter.is_none_or(|f| i.kind == f))
                    .take(n)
                    .cloned()
                    .collect()
            })
            .unwrap_or_default();
        // Score every document (cold ones in parallel).
        let handles: Vec<_> = items
            .iter()
            .map(|item| {
                let (this, fed, link) = (Arc::clone(self), fed.clone(), item.link.clone());
                tokio::spawn(async move {
                    this.t
                        .fed_doc
                        .get(&link.clone(), move || async move {
                            let text = fed
                                .document(&link)
                                .await
                                .map_err(|e| provider_error_code(&e))?;
                            Ok(score_text(&text))
                        })
                        .await
                })
            })
            .collect();
        let mut scores: Vec<Option<DocScore>> = Vec::new();
        let mut pending = 0;
        for h in handles {
            match h.await {
                Ok(snap) => {
                    agg.refreshing |= snap.refreshing;
                    let v = snap.value.as_ref().map(|(v, _)| v.as_ref().clone());
                    pending += usize::from(v.is_none());
                    scores.push(v);
                }
                Err(_) => {
                    pending += 1;
                    scores.push(None);
                }
            }
        }
        resp.refreshing = agg.refreshing;
        resp.source = agg.source(FED_BOARD, false);
        resp.notes.insert("lexicon".into(), LEXICON_VERSION.into());
        resp.notes
            .insert("documents".into(), items.len().to_string());
        resp.notes.insert("pending".into(), pending.to_string());
        let at = |i: &FedItem| Some(i.published.as_millisecond() as f64);
        resp.tables.push(
            TableBuilder::new("documents")
                .num("date", items.iter().map(at).collect())
                .text(
                    "kind",
                    items.iter().map(|i| Some(i.kind.to_owned())).collect(),
                )
                .text(
                    "title",
                    items.iter().map(|i| Some(i.title.clone())).collect(),
                )
                .num(
                    "score",
                    scores
                        .iter()
                        .map(|s| s.as_ref().and_then(|s| s.score))
                        .collect(),
                )
                .num(
                    "net_1000",
                    scores
                        .iter()
                        .map(|s| s.as_ref().and_then(|s| s.net))
                        .collect(),
                )
                .num(
                    "hawk",
                    scores.iter().map(|s| s.as_ref().map(|s| s.hawk)).collect(),
                )
                .num(
                    "dove",
                    scores.iter().map(|s| s.as_ref().map(|s| s.dove)).collect(),
                )
                .num(
                    "hits",
                    scores
                        .iter()
                        .map(|s| s.as_ref().map(|s| s.hits as f64))
                        .collect(),
                )
                .num(
                    "words",
                    scores
                        .iter()
                        .map(|s| s.as_ref().map(|s| s.words as f64))
                        .collect(),
                )
                .text(
                    "cues",
                    scores
                        .iter()
                        .map(|s| s.as_ref().map(|s| s.cues.join(" · ")))
                        .collect(),
                )
                .text("link", items.iter().map(|i| Some(i.link.clone())).collect())
                .build(),
        );
        let points: Vec<(Timestamp, f64)> = items
            .iter()
            .zip(&scores)
            .filter_map(|(i, s)| {
                let s = s.as_ref()?;
                (s.hits >= min_hits).then_some((i.published, s.score?))
            })
            .collect();
        let idx = rolling(&points, SignedDuration::from_hours(24 * window_days));
        if let Some(last) = idx.last() {
            resp.notes.insert("index".into(), fmt_num(Some(last.2), 2));
        }
        if let Some((i, s)) = items
            .iter()
            .zip(&scores)
            .find(|(i, s)| i.kind == "statement" && s.is_some())
        {
            resp.notes.insert(
                "last_statement".into(),
                format!(
                    "{} ({})",
                    fmt_num(s.as_ref().and_then(|s| s.score), 2),
                    i.published
                ),
            );
        }
        resp.notes
            .insert("window_days".into(), window_days.to_string());
        resp.notes.insert("min_hits".into(), min_hits.to_string());
        resp.tables.push(
            TableBuilder::new("index")
                .num(
                    "date",
                    idx.iter()
                        .map(|p| Some(p.0.as_millisecond() as f64))
                        .collect(),
                )
                .num("score", idx.iter().map(|p| Some(p.1)).collect())
                .num("rolling", idx.iter().map(|p| Some(p.2)).collect())
                .build(),
        );
        // Topic split over the scored documents.
        let mut topics: std::collections::BTreeMap<String, f64> = std::collections::BTreeMap::new();
        for s in scores.iter().flatten() {
            for (k, v) in &s.topics {
                *topics.entry(k.clone()).or_default() += v;
            }
        }
        resp.tables.push(
            TableBuilder::new("topics")
                .text("topic", topics.keys().map(|k| Some(k.clone())).collect())
                .num("net", topics.values().map(|v| Some(*v)).collect())
                .build(),
        );
        Ok(resp)
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::float_cmp)]
    use super::*;

    #[test]
    fn rolling_mean_over_a_window() {
        let t = |s: i64| Timestamp::from_second(s * 86_400).unwrap();
        let r = rolling(
            &[(t(10), 1.0), (t(1), -1.0), (t(100), 0.5)],
            SignedDuration::from_hours(24 * 30),
        );
        assert_eq!(r[0].2, -1.0);
        assert_eq!(r[1].2, 0.0);
        assert_eq!(r[2].2, 0.5);
        let s = score_text("The Committee decided to raise the target range.");
        assert_eq!(s.score, Some(1.0));
    }
}
