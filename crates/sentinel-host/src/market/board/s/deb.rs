//! `DEB` (PersonalBB `derivs.ts` DEB / `debentures.py`): Brazilian debentures. The SND
//! characteristics file (registered issues: issuer, coupon, maturity, quantities, face
//! values, Law 12.431) joined by code with ANBIMA's indicative rates (rate, bid/ask, PU,
//! % of par, duration). ANBIMA keeps only the last five business days online; those
//! days are read (newest first) and a code's detail shows them.
//!
//! Key `*` lists issues (params `q`: issuer words, code or CNPJ digits; `index`: `DI+`,
//! `%DI`, `IPCA`, `PRE`, `IGPM`; `priced`: `1` = ANBIMA-priced only); a debenture code
//! shows its terms and ANBIMA days. Ratings have no free source; B3 trade bulletins and
//! CRI/CRA terms are not read.

use std::collections::HashMap;
use std::sync::Arc;

use jiff::civil::Date;
use jiff::Timestamp;
use sentinel_core::calendar::Anbima;
use sentinel_core::shp1::{BoardReq, BoardResp, TableBuilder, INVALID_ARGUMENT};
use sentinel_providers::official::debentures::{AnbimaDeb, SndDeb, ANBIMA_DEB, SND};

use super::{iso, sp_date};
use crate::ingest::source::provider_error_code;
use crate::market::board::n::{fold, Agg};
use crate::market::board::{fmt_num, missing, param, BoardResult, BoardService};

/// ANBIMA days kept (all that is online).
const DAYS: usize = 5;
/// Business days tried to find them.
const LOOKBACK: usize = 8;
/// Most rows of a list.
const MAX_ROWS: usize = 2_000;

/// ANBIMA's online days, newest first.
pub type AnbimaDay = Vec<(Date, Vec<AnbimaDeb>)>;

/// `DI+`, `%DI`, `IPCA`, `PRE`, `IGPM` of an ANBIMA coupon label or an SND index.
#[must_use]
pub fn index_class(label: &str) -> &'static str {
    let l = label.to_ascii_uppercase();
    if l.contains("% DO DI") || l.contains("%DI") {
        "%DI"
    } else if l.starts_with("DI") {
        "DI+"
    } else if l.contains("IPCA") {
        "IPCA"
    } else if l.contains("IGP") {
        "IGPM"
    } else if l.contains("PRE") || l.contains("PR\u{c9}") {
        "PRE"
    } else {
        "OTHER"
    }
}

/// The SND coupon as text (`DI + 1.60%`, `106.00% DI`, `IPCA + 6.50%`).
fn snd_label(s: &SndDeb) -> String {
    let idx = s.index.trim();
    match (index_class(idx), s.multiplier, s.spread) {
        ("DI+", Some(m), _) if (m - 100.0).abs() > 1e-9 && m > 0.0 => format!("{m:.2}% DI"),
        (_, _, Some(sp)) if sp > 0.0 => format!("{idx} + {sp:.2}%"),
        _ => idx.to_owned(),
    }
}

impl BoardService {
    /// ANBIMA's online days (shared by `DEB` and `CRED`).
    pub(crate) async fn anbima_days(
        self: &Arc<Self>,
    ) -> Option<crate::market::keyed::Snap<AnbimaDay>> {
        let client = self.src.s.deb.clone()?;
        let clock = Arc::clone(&self.clock);
        Some(
            self.s
                .anbima
                .get("anbima", move || async move {
                    let mut d = sp_date(clock.now());
                    let mut out = Vec::new();
                    let mut tried = 0;
                    let mut err = None;
                    while tried < LOOKBACK && out.len() < DAYS {
                        if Anbima::is_business_day(d).unwrap_or(false) {
                            tried += 1;
                            match client.anbima(d).await {
                                Ok(Some(rows)) => out.push((d, rows)),
                                Ok(None) => {}
                                Err(e) => err = err.or(Some(provider_error_code(&e))),
                            }
                        }
                        d = d.yesterday().map_err(|_| "NO_DATA")?;
                    }
                    if out.is_empty() {
                        return Err(err.unwrap_or("NO_DATA"));
                    }
                    Ok(out)
                })
                .await,
        )
    }

    pub(crate) async fn deb_board(
        self: &Arc<Self>,
        req: &BoardReq,
        as_of: Timestamp,
    ) -> BoardResult {
        let mut resp = BoardResp::empty(req, missing(SND, false));
        let (Some(client), Some(anb)) = (self.src.s.deb.clone(), self.anbima_days().await) else {
            return Ok(resp);
        };
        let snd = self
            .s
            .snd
            .get("snd", move || async move {
                client.snd().await.map_err(|e| provider_error_code(&e))
            })
            .await;
        let mut agg = Agg::default();
        let issues = agg.add(&snd, as_of);
        let days = agg.add(&anb, as_of);
        resp.refreshing = agg.refreshing;
        resp.source = agg.source("snd+anbima", false);
        let (Some(issues), days) = (issues, days) else {
            return Ok(resp);
        };
        let latest: HashMap<&str, &AnbimaDeb> = days
            .and_then(|d| d.first())
            .map(|(_, rows)| rows.iter().map(|r| (r.code.as_str(), r)).collect())
            .unwrap_or_default();
        resp.notes.insert(
            "anbima_date".into(),
            days.and_then(|d| d.first())
                .map_or_else(|| "unavailable".to_owned(), |(d, _)| d.to_string()),
        );
        resp.notes
            .insert("anbima_days".into(), days.map_or(0, Vec::len).to_string());
        if req.key != "*" {
            let code = req.key.trim().to_ascii_uppercase();
            if !code.bytes().all(|b| b.is_ascii_alphanumeric()) {
                return Err((INVALID_ARGUMENT, "DEB key is * or a debenture code"));
            }
            let terms = issues.iter().find(|s| s.code == code);
            resp.notes.insert("code".into(), code.clone());
            if let Some(s) = terms {
                let n = &mut resp.notes;
                n.insert("issuer".into(), s.issuer.clone());
                n.insert("series".into(), s.series.clone());
                n.insert("isin".into(), s.isin.clone().unwrap_or_default());
                n.insert("status".into(), s.status.clone());
                n.insert("coupon".into(), snd_label(s));
                n.insert("issue_date".into(), iso(s.issue_date).unwrap_or_default());
                n.insert("maturity".into(), iso(s.maturity).unwrap_or_default());
                n.insert("qty_issued".into(), fmt_num(s.qty_issued, 0));
                n.insert("qty_outstanding".into(), fmt_num(s.qty_outstanding, 0));
                n.insert("face_issue".into(), fmt_num(s.face_issue, 2));
                n.insert("face_now".into(), fmt_num(s.face_now, 6));
                n.insert(
                    "outstanding".into(),
                    fmt_num(s.qty_outstanding.zip(s.face_now).map(|(q, f)| q * f), 0),
                );
                n.insert(
                    "incentivized".into(),
                    if s.incentivized { "yes" } else { "no" }.into(),
                );
                n.insert("cnpj".into(), s.cnpj.clone().unwrap_or_default());
            } else if !days.is_some_and(|d| d.iter().any(|(_, r)| r.iter().any(|x| x.code == code)))
            {
                resp.notes.insert("found".into(), "no".into());
            }
            let hist: Vec<(Date, &AnbimaDeb)> = days
                .map(|d| {
                    d.iter()
                        .filter_map(|(day, rows)| {
                            rows.iter().find(|r| r.code == code).map(|r| (*day, r))
                        })
                        .collect()
                })
                .unwrap_or_default();
            if let Some((_, r)) = hist.first() {
                resp.notes
                    .insert("anbima_label".into(), r.index_label.clone());
                resp.notes.insert("name".into(), r.name.clone());
            }
            resp.tables.push(
                TableBuilder::new("anbima")
                    .text(
                        "date",
                        hist.iter().map(|(d, _)| Some(d.to_string())).collect(),
                    )
                    .text(
                        "index_label",
                        hist.iter()
                            .map(|(_, r)| Some(r.index_label.clone()))
                            .collect(),
                    )
                    .num("bid", hist.iter().map(|(_, r)| r.bid).collect())
                    .num("ask", hist.iter().map(|(_, r)| r.ask).collect())
                    .num("rate", hist.iter().map(|(_, r)| r.rate).collect())
                    .num("pu", hist.iter().map(|(_, r)| r.pu).collect())
                    .num("pct_par", hist.iter().map(|(_, r)| r.pct_par).collect())
                    .num("duration", hist.iter().map(|(_, r)| r.duration).collect())
                    .text(
                        "ntnb_ref",
                        hist.iter().map(|(_, r)| iso(r.ntnb_ref)).collect(),
                    )
                    .build(),
            );
            return Ok(resp);
        }
        let q = param(req, "q").map(|s| fold(&s));
        let digits: Option<String> = q
            .as_ref()
            .map(|s| s.chars().filter(char::is_ascii_digit).collect::<String>())
            .filter(|d| d.len() >= 8);
        let index = param(req, "index");
        let priced = param(req, "priced").as_deref() == Some("1");
        let mut rows: Vec<(&SndDeb, Option<&AnbimaDeb>)> = issues
            .iter()
            .map(|s| (s, latest.get(s.code.as_str()).copied()))
            .filter(|(s, a)| {
                let cls = a.map_or_else(|| index_class(&s.index), |a| index_class(&a.index_label));
                let text_ok = q.as_ref().is_none_or(|q| {
                    let issuer = fold(&s.issuer);
                    let code = s.code.to_ascii_lowercase();
                    digits.as_ref().map_or_else(
                        || {
                            q.split_whitespace()
                                .all(|w| issuer.contains(w) || code == w)
                        },
                        |d| s.cnpj.as_deref().is_some_and(|c| c.contains(d.as_str())),
                    )
                });
                text_ok && index.as_deref().is_none_or(|i| i == cls) && (!priced || a.is_some())
            })
            .collect();
        let found = rows.len();
        rows.sort_by(|a, b| {
            let out = |x: &SndDeb| x.qty_outstanding.zip(x.face_now).map(|(q, f)| q * f);
            out(b.0)
                .partial_cmp(&out(a.0))
                .unwrap_or(std::cmp::Ordering::Equal)
        });
        rows.truncate(MAX_ROWS);
        resp.notes.insert("found".into(), found.to_string());
        resp.notes.insert("shown".into(), rows.len().to_string());
        resp.tables.push(
            TableBuilder::new("debentures")
                .text(
                    "code",
                    rows.iter().map(|(s, _)| Some(s.code.clone())).collect(),
                )
                .text(
                    "issuer",
                    rows.iter().map(|(s, _)| Some(s.issuer.clone())).collect(),
                )
                .text(
                    "coupon",
                    rows.iter()
                        .map(|(s, a)| {
                            Some(a.map_or_else(|| snd_label(s), |a| a.index_label.clone()))
                        })
                        .collect(),
                )
                .text(
                    "index",
                    rows.iter()
                        .map(|(s, a)| {
                            Some(
                                a.map_or_else(
                                    || index_class(&s.index),
                                    |a| index_class(&a.index_label),
                                )
                                .to_owned(),
                            )
                        })
                        .collect(),
                )
                .text(
                    "maturity",
                    rows.iter().map(|(s, _)| iso(s.maturity)).collect(),
                )
                .num(
                    "issue_size",
                    rows.iter()
                        .map(|(s, _)| s.qty_issued.zip(s.face_issue).map(|(q, f)| q * f))
                        .collect(),
                )
                .num(
                    "outstanding",
                    rows.iter()
                        .map(|(s, _)| s.qty_outstanding.zip(s.face_now).map(|(q, f)| q * f))
                        .collect(),
                )
                .num(
                    "anbima_rate",
                    rows.iter().map(|(_, a)| a.and_then(|a| a.rate)).collect(),
                )
                .num(
                    "anbima_pu",
                    rows.iter().map(|(_, a)| a.and_then(|a| a.pu)).collect(),
                )
                .num(
                    "pct_par",
                    rows.iter()
                        .map(|(_, a)| a.and_then(|a| a.pct_par))
                        .collect(),
                )
                .num(
                    "duration_y",
                    rows.iter()
                        .map(|(_, a)| a.and_then(|a| a.duration).map(|d| d / 252.0))
                        .collect(),
                )
                .text(
                    "incentivized",
                    rows.iter()
                        .map(|(s, _)| Some(if s.incentivized { "yes" } else { "" }.to_owned()))
                        .collect(),
                )
                .build(),
        );
        let _ = ANBIMA_DEB;
        Ok(resp)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn coupon_labels_classify() {
        assert_eq!(index_class("DI + 1,6%"), "DI+");
        assert_eq!(index_class("106% do DI"), "%DI");
        assert_eq!(index_class("IPCA + 7,4%"), "IPCA");
        assert_eq!(index_class("PREFIXADO 13%"), "PRE");
        assert_eq!(index_class("PR\u{c9}"), "PRE");
        assert_eq!(index_class("IGP-M"), "IGPM");
        let s = SndDeb {
            index: "DI".into(),
            multiplier: Some(106.0),
            ..SndDeb::default()
        };
        assert_eq!(snd_label(&s), "106.00% DI");
    }
}
