//! `ATTN`: public attention (PersonalBB `attention.py` + `sources/wikimedia.py`): daily
//! human Wikipedia views of a company's article with 7/30-day averages, the 7-day mean's
//! z-score against the prior baseline, its ratio and the peak; `*` ranks the default
//! basket by z-score (spikes first). The article mapping is explicit (param `article`,
//! else the reviewed curated table); an unmapped ticker is `NOT_COVERED`, never guessed.
//!
//! Params: `project` (`EN` | `PT`, default `EN`), `days` (14–365, default 90), `article`.
//! Values carry their capture time (`known_at`, Rule D3); the last day is yesterday (UTC).

use std::sync::Arc;

use jiff::{Span, Timestamp};
use sentinel_core::shp1::{BoardReq, BoardResp, TableBuilder};
use sentinel_providers::official::wikimedia::{
    curated_article, norm_ticker, DayViews, Wikimedia, DEFAULT_BASKET, WIKIMEDIA,
};

use crate::ingest::source::provider_error_code;
use crate::market::board::{
    day_ms, fmt_num, missing, param, source_of, unavailable, BoardResult, BoardService,
};

/// The z-score / ratio of a spike.
const SPIKE_Z: f64 = 2.0;
const SPIKE_RATIO: f64 = 1.5;

/// Attention statistics of a daily series (PersonalBB `compute_attention`).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Attention {
    pub ma7: Vec<Option<f64>>,
    pub ma30: Vec<Option<f64>>,
    pub last: Option<f64>,
    pub avg_7d: Option<f64>,
    pub avg_30d: Option<f64>,
    pub avg_base: Option<f64>,
    pub z_7d: Option<f64>,
    pub ratio_7d: Option<f64>,
    pub peak: Option<(jiff::civil::Date, f64)>,
    pub spike: bool,
}

fn mean(v: &[f64]) -> Option<f64> {
    (!v.is_empty()).then(|| v.iter().sum::<f64>() / v.len() as f64)
}

fn stdev(v: &[f64]) -> Option<f64> {
    let m = mean(v)?;
    (v.len() >= 2)
        .then(|| (v.iter().map(|x| (x - m).powi(2)).sum::<f64>() / (v.len() - 1) as f64).sqrt())
}

/// Rolling 7/30-day means, the recent week's z-score against the prior baseline (σ floored
/// by √μ and 1 so tiny counts never spike), the ratio and the peak.
#[must_use]
pub fn attention(rows: &[DayViews]) -> Attention {
    let vals: Vec<f64> = rows.iter().map(|r| r.views).collect();
    let mut out = Attention::default();
    for i in 0..vals.len() {
        let w7 = &vals[i.saturating_sub(6)..=i];
        let w30 = &vals[i.saturating_sub(29)..=i];
        out.ma7.push(if w7.len() >= 3 { mean(w7) } else { None });
        out.ma30
            .push(if w30.len() >= 10 { mean(w30) } else { None });
    }
    let Some(&last) = vals.last() else {
        return out;
    };
    out.last = Some(last);
    out.avg_7d = mean(&vals[vals.len().saturating_sub(7)..]);
    out.avg_30d = mean(&vals[vals.len().saturating_sub(30)..]);
    let base = if vals.len() >= 21 {
        &vals[..vals.len() - 7]
    } else {
        &vals[..]
    };
    out.avg_base = mean(base);
    if let (Some(mu), Some(sd), Some(a7)) = (out.avg_base, stdev(base), out.avg_7d) {
        if base.len() >= 14 {
            out.z_7d = Some((a7 - mu) / sd.max(mu.max(1.0).sqrt()).max(1.0));
        }
    }
    out.ratio_7d = match (out.avg_7d, out.avg_base) {
        (Some(a), Some(b)) if b > 0.0 => Some(a / b),
        _ => None,
    };
    out.peak = rows
        .iter()
        .max_by(|a, b| a.views.total_cmp(&b.views))
        .map(|r| (r.date, r.views));
    out.spike =
        out.z_7d.is_some_and(|z| z >= SPIKE_Z) && out.ratio_7d.unwrap_or(0.0) >= SPIKE_RATIO;
    out
}

/// The Wikimedia project of the `project` param.
fn project_of(req: &BoardReq) -> &'static str {
    match param(req, "project").as_deref() {
        Some("PT") => "pt.wikipedia",
        _ => "en.wikipedia",
    }
}

impl BoardService {
    /// Fetches (cached) the views of `article`.
    async fn views(
        self: &Arc<Self>,
        wiki: &Wikimedia,
        project: &'static str,
        article: &str,
        days: i64,
    ) -> crate::market::keyed::Snap<Vec<DayViews>> {
        let end = self
            .clock
            .now()
            .to_zoned_datetime(jiff::tz::TimeZone::UTC)
            .date()
            .yesterday()
            .unwrap_or_default();
        let start = end.checked_sub(Span::new().days(days - 1)).unwrap_or(end);
        let wiki = wiki.clone();
        let art = article.to_owned();
        self.n
            .attn
            .get(
                &format!("attn:{project}:{article}:{days}:{end}"),
                move || async move {
                    wiki.daily(project, &art, start, end)
                        .await
                        .map_err(|e| provider_error_code(&e))
                },
            )
            .await
    }

    pub(crate) async fn attn_board(
        self: &Arc<Self>,
        req: &BoardReq,
        as_of: Timestamp,
    ) -> BoardResult {
        let mut resp = BoardResp::empty(req, missing(WIKIMEDIA, false));
        let Some(wiki) = self.src.n.wikimedia.clone() else {
            return Ok(resp);
        };
        let project = project_of(req);
        let days: i64 = param(req, "days")
            .and_then(|d| d.parse().ok())
            .unwrap_or(90_i64)
            .clamp(14, 365);
        resp.notes.insert("project".into(), project.to_owned());
        if req.key == "*" {
            return self
                .attn_rank(resp, &wiki, project, days.max(30), as_of)
                .await;
        }
        let explicit = req
            .params
            .get("article")
            .map(|a| a.trim().replace(' ', "_"))
            .filter(|a| !a.is_empty());
        let (article, mapping) = match explicit {
            Some(a) => (a, "explicit"),
            None => match curated_article(&req.key, project) {
                Some(a) => (a.to_owned(), "curated"),
                None => {
                    resp.source = unavailable(WIKIMEDIA, false, "NOT_COVERED");
                    resp.notes.insert(
                        "why".into(),
                        "No reviewed Wikipedia article for this ticker: pass one in Article."
                            .into(),
                    );
                    return Ok(resp);
                }
            },
        };
        resp.notes.insert("ticker".into(), norm_ticker(&req.key));
        resp.notes.insert("article".into(), article.clone());
        resp.notes.insert("mapping".into(), mapping.to_owned());
        resp.notes.insert(
            "url".into(),
            format!("https://{project}.org/wiki/{article}"),
        );
        let snap = self.views(&wiki, project, &article, days).await;
        resp.refreshing = snap.refreshing;
        resp.source = source_of(&snap, as_of, WIKIMEDIA, false);
        let Some((rows, _)) = snap.visible(as_of) else {
            return Ok(resp);
        };
        let a = attention(rows);
        for (k, v, dp) in [
            ("last_views", a.last, 0),
            ("avg_7d", a.avg_7d, 1),
            ("avg_30d", a.avg_30d, 1),
            ("avg_base", a.avg_base, 1),
            ("z_7d", a.z_7d, 2),
            ("ratio_7d", a.ratio_7d, 2),
        ] {
            resp.notes.insert(k.into(), fmt_num(v, dp));
        }
        if let Some((d, v)) = a.peak {
            resp.notes.insert("peak".into(), format!("{d} ({v:.0})"));
        }
        resp.notes
            .insert("spike".into(), if a.spike { "YES" } else { "no" }.into());
        resp.tables.push(
            TableBuilder::new("views")
                .num("date", rows.iter().map(|r| day_ms(r.date)).collect())
                .text(
                    "day",
                    rows.iter().map(|r| Some(r.date.to_string())).collect(),
                )
                .num("views", rows.iter().map(|r| Some(r.views)).collect())
                .num("ma7", a.ma7)
                .num("ma30", a.ma30)
                .build(),
        );
        Ok(resp)
    }

    async fn attn_rank(
        self: &Arc<Self>,
        mut resp: BoardResp,
        wiki: &Wikimedia,
        project: &'static str,
        days: i64,
        as_of: Timestamp,
    ) -> BoardResult {
        struct Row {
            ticker: String,
            article: Option<String>,
            a: Option<Attention>,
            spark: Option<String>,
            error: Option<String>,
        }
        let mut rows = Vec::new();
        let mut agg = super::Agg::default();
        for t in DEFAULT_BASKET {
            let Some(article) = curated_article(t, project) else {
                continue;
            };
            let snap = self.views(wiki, project, article, days).await;
            let (a, spark) = match agg.add(&snap, as_of) {
                Some(v) => (
                    Some(attention(v)),
                    Some(
                        v.iter()
                            .skip(v.len().saturating_sub(21))
                            .map(|d| format!("{:.0}", d.views))
                            .collect::<Vec<_>>()
                            .join(" "),
                    ),
                ),
                None => (None, None),
            };
            rows.push(Row {
                ticker: t.to_owned(),
                article: Some(article.to_owned()),
                error: if a.is_none() {
                    snap.error.map(str::to_owned)
                } else {
                    None
                },
                a,
                spark,
            });
        }
        rows.sort_by(|x, y| {
            let key = |r: &Row| {
                (
                    r.a.is_none(),
                    !r.a.as_ref().is_some_and(|a| a.spike),
                    -r.a.as_ref().and_then(|a| a.z_7d).unwrap_or(-1e9),
                )
            };
            let (a, b) = (key(x), key(y));
            a.0.cmp(&b.0)
                .then(a.1.cmp(&b.1))
                .then(a.2.total_cmp(&b.2))
                .then(x.ticker.cmp(&y.ticker))
        });
        resp.refreshing = agg.refreshing;
        resp.source = agg.source(WIKIMEDIA, false);
        let a = |f: fn(&Attention) -> Option<f64>| -> Vec<Option<f64>> {
            rows.iter().map(|r| r.a.as_ref().and_then(f)).collect()
        };
        resp.notes
            .insert("universe".into(), "default basket".into());
        resp.notes.insert("days".into(), days.to_string());
        resp.tables.push(
            TableBuilder::new("rank")
                .text(
                    "ticker",
                    rows.iter().map(|r| Some(r.ticker.clone())).collect(),
                )
                .text("article", rows.iter().map(|r| r.article.clone()).collect())
                .num("last_views", a(|x| x.last))
                .num("avg_7d", a(|x| x.avg_7d))
                .num("avg_30d", a(|x| x.avg_30d))
                .num("z_7d", a(|x| x.z_7d))
                .num("ratio_7d", a(|x| x.ratio_7d))
                .text(
                    "peak_date",
                    rows.iter()
                        .map(|r| r.a.as_ref().and_then(|a| a.peak).map(|p| p.0.to_string()))
                        .collect(),
                )
                .text(
                    "spike",
                    rows.iter()
                        .map(|r| {
                            r.a.as_ref()
                                .map(|a| if a.spike { "SPIKE" } else { "" }.to_owned())
                        })
                        .collect(),
                )
                .text("spark", rows.iter().map(|r| r.spark.clone()).collect())
                .text("error", rows.iter().map(|r| r.error.clone()).collect())
                .build(),
        );
        Ok(resp)
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::float_cmp)]
    use super::*;

    fn series(vals: &[f64]) -> Vec<DayViews> {
        let start: jiff::civil::Date = "2026-09-01".parse().unwrap();
        vals.iter()
            .enumerate()
            .map(|(i, v)| DayViews {
                date: start.checked_add(Span::new().days(i as i64)).unwrap(),
                views: *v,
            })
            .collect()
    }

    #[test]
    fn a_late_jump_is_a_spike() {
        let mut v = vec![1000.0; 53];
        for (i, x) in v.iter_mut().enumerate() {
            *x += (i % 7) as f64 * 20.0;
        }
        v.extend([4000.0; 7]);
        let a = attention(&series(&v));
        assert!(a.spike);
        assert!(a.z_7d.unwrap() > 2.0);
        assert_eq!(a.last, Some(4000.0));
        assert_eq!(a.ma7[0], None);
        assert!(a.ma7[2].is_some());
        assert!(a.ma30[8].is_none() && a.ma30[9].is_some());
        let flat = attention(&series(&[100.0; 40]));
        assert!(!flat.spike);
        assert_eq!(flat.ratio_7d, Some(1.0));
    }
}
