//! `CRPR` (PersonalBB `crpr.py`): sovereign credit ratings of S&P, Fitch and Moody's
//! from Wikipedia's list of countries by credit rating (CC BY-SA, keyless): rating,
//! outlook and action date per agency, the average notch (21 = AAA) and the split
//! between agencies. Key `*` lists every country (param `q`: name words; `grade`: `IG`
//! or `HY` by the average notch); a country name shows its three ratings. A rating whose
//! action date is after `as_of` is withheld; histories are not read (no free source).

use std::collections::BTreeSet;
use std::sync::Arc;

use jiff::Timestamp;
use sentinel_core::shp1::{BoardReq, BoardResp, TableBuilder, INVALID_ARGUMENT};
use sentinel_providers::official::sovereign_ratings::{
    rating_notch, SovRating, AGENCIES, WIKIPEDIA_RATINGS,
};

use super::auct::known_from;
use crate::ingest::source::provider_error_code;
use crate::market::board::n::fold;
use crate::market::board::{missing, param, source_of, BoardResult, BoardService};

/// Notch of the last investment grade (BBB- / Baa3).
const IG_NOTCH: f64 = 12.0;

/// One country's three ratings (agency order of [`AGENCIES`]).
type Row<'a> = (&'a str, [Option<&'a SovRating>; 3]);

impl BoardService {
    pub(crate) async fn crpr_board(
        self: &Arc<Self>,
        req: &BoardReq,
        as_of: Timestamp,
    ) -> BoardResult {
        let mut resp = BoardResp::empty(req, missing(WIKIPEDIA_RATINGS, false));
        let grade = param(req, "grade");
        if grade.as_deref().is_some_and(|g| g != "IG" && g != "HY") {
            return Err((INVALID_ARGUMENT, "grade is IG or HY"));
        }
        let Some(client) = self.src.s.wiki.clone() else {
            return Ok(resp);
        };
        let snap = self
            .s
            .crpr
            .get("ratings", move || async move {
                client.ratings().await.map_err(|e| provider_error_code(&e))
            })
            .await;
        resp.refreshing = snap.refreshing;
        resp.source = source_of(&snap, as_of, WIKIPEDIA_RATINGS, false);
        let Some((all, _)) = snap.visible(as_of) else {
            return Ok(resp);
        };
        let countries: BTreeSet<&str> = all
            .values()
            .flat_map(|m| m.keys().map(String::as_str))
            .collect();
        let known = |r: &&SovRating| {
            r.date
                .is_none_or(|d| known_from(d, "UTC").is_some_and(|k| k <= as_of))
        };
        let rows: Vec<Row> = countries
            .into_iter()
            .map(|c| {
                let mut r = [None; 3];
                for (i, (key, _)) in AGENCIES.iter().enumerate() {
                    r[i] = all.get(key).and_then(|m| m.get(c)).filter(known);
                }
                (c, r)
            })
            .collect();
        let notches = |r: &Row| -> Vec<f64> {
            r.1.iter()
                .flatten()
                .filter_map(|x| rating_notch(&x.rating))
                .map(f64::from)
                .collect()
        };
        let avg = |r: &Row| {
            let n = notches(r);
            #[allow(clippy::cast_precision_loss)]
            (!n.is_empty()).then(|| n.iter().sum::<f64>() / n.len() as f64)
        };
        resp.notes
            .insert("license".into(), "Wikipedia, CC BY-SA 4.0".into());
        resp.notes.insert(
            "notch_scale".into(),
            "21 = AAA, 12 = BBB- (last IG), 0 = D".into(),
        );
        if req.key != "*" {
            let q = fold(req.key.trim());
            let Some(row) = rows.iter().find(|r| fold(r.0) == q) else {
                resp.notes.insert("found".into(), "no".into());
                return Ok(resp);
            };
            resp.notes.insert("country".into(), row.0.to_owned());
            if let Some(a) = avg(row) {
                resp.notes.insert("avg_notch".into(), format!("{a:.1}"));
                resp.notes.insert(
                    "grade".into(),
                    if a >= IG_NOTCH { "IG" } else { "HY" }.into(),
                );
            }
            resp.tables.push(
                TableBuilder::new("agencies")
                    .text(
                        "agency",
                        AGENCIES.iter().map(|a| Some(a.1.to_owned())).collect(),
                    )
                    .text(
                        "rating",
                        row.1.iter().map(|r| r.map(|x| x.rating.clone())).collect(),
                    )
                    .num(
                        "notch",
                        row.1
                            .iter()
                            .map(|r| r.and_then(|x| rating_notch(&x.rating)).map(f64::from))
                            .collect(),
                    )
                    .text(
                        "outlook",
                        row.1
                            .iter()
                            .map(|r| r.and_then(|x| x.outlook.clone()))
                            .collect(),
                    )
                    .text(
                        "date",
                        row.1
                            .iter()
                            .map(|r| r.and_then(|x| x.date).map(|d| d.to_string()))
                            .collect(),
                    )
                    .text(
                        "reference",
                        row.1
                            .iter()
                            .map(|r| r.and_then(|x| x.reference.clone()))
                            .collect(),
                    )
                    .build(),
            );
            return Ok(resp);
        }
        let q = param(req, "q").map(|s| fold(&s));
        let rows: Vec<&Row> = rows
            .iter()
            .filter(|r| {
                let name = fold(r.0);
                q.as_ref()
                    .is_none_or(|q| q.split_whitespace().all(|w| name.contains(w)))
            })
            .filter(|r| match (grade.as_deref(), avg(r)) {
                (None, _) => true,
                (Some("IG"), Some(a)) => a >= IG_NOTCH,
                (Some("HY"), Some(a)) => a < IG_NOTCH,
                _ => false,
            })
            .collect();
        resp.notes
            .insert("countries".into(), rows.len().to_string());
        let mut t = TableBuilder::new("ratings").text(
            "country",
            rows.iter().map(|r| Some(r.0.to_owned())).collect(),
        );
        for (i, (key, _)) in AGENCIES.iter().enumerate() {
            let k = key.to_ascii_lowercase();
            t = t
                .text(
                    &k,
                    rows.iter()
                        .map(|r| r.1[i].map(|x| x.rating.clone()))
                        .collect(),
                )
                .text(
                    &format!("{k}_outlook"),
                    rows.iter()
                        .map(|r| r.1[i].and_then(|x| x.outlook.clone()))
                        .collect(),
                )
                .text(
                    &format!("{k}_date"),
                    rows.iter()
                        .map(|r| r.1[i].and_then(|x| x.date).map(|d| d.to_string()))
                        .collect(),
                );
        }
        resp.tables.push(
            t.num("avg_notch", rows.iter().map(|r| avg(r)).collect())
                .num(
                    "split",
                    rows.iter()
                        .map(|r| {
                            let n = notches(r);
                            let lo = n.iter().copied().reduce(f64::min)?;
                            let hi = n.iter().copied().reduce(f64::max)?;
                            Some(hi - lo)
                        })
                        .collect(),
                )
                .build(),
        );
        Ok(resp)
    }
}
