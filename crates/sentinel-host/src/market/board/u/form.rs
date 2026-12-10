//! `FORM`: the macro formula workbench (PersonalBB `CALC`, renamed). The key is the
//! formula (`sentinel_core::macro_lab::form` grammar); the host fetches every series it
//! reads (FRED/ALFRED with vintages, catalogued BCB SGS codes), folds each to the values
//! known at `as_of` and evaluates the formula. Param `years` (1–30, default 10).

use std::collections::BTreeMap;
use std::sync::Arc;

use jiff::Timestamp;
use sentinel_core::macro_lab::form::{eval, parse, SeriesRef, Val};
use sentinel_core::macro_lab::Series;
use sentinel_core::shp1::{BoardReq, BoardResp, TableBuilder, INVALID_ARGUMENT};

use super::{iso, Gather};
use crate::market::board::{fmt_num, missing, param, BoardResult, BoardService};

impl BoardService {
    pub(crate) async fn form_board(
        self: &Arc<Self>,
        req: &BoardReq,
        as_of: Timestamp,
    ) -> BoardResult {
        let expr = parse(&req.key).map_err(|_| (INVALID_ARGUMENT, "bad formula"))?;
        let refs = expr.series();
        if refs.is_empty() {
            return Err((INVALID_ARGUMENT, "the formula reads no series"));
        }
        let years: i16 = param(req, "years")
            .and_then(|y| y.parse().ok())
            .unwrap_or(10_i16)
            .clamp(1, 30);
        let mut resp = BoardResp::empty(req, missing("fred_alfred+bcb", false));
        let snaps = self.u_many(&refs, years, as_of).await;
        let mut g = Gather::default();
        let mut data: BTreeMap<SeriesRef, Series> = BTreeMap::new();
        let mut inputs = Vec::new();
        for (r, snap) in refs.iter().zip(&snaps) {
            let vals = g.series(snap, as_of);
            inputs.push((
                r.text(),
                vals.as_ref().map(|v| Series::new(v.clone())),
                snap.error,
            ));
            if let Some(v) = vals {
                data.insert(r.clone(), Series::new(v));
            }
        }
        resp.refreshing = g.refreshing;
        let providers = match (
            refs.iter().any(|r| matches!(r, SeriesRef::Fred(_))),
            refs.iter().any(|r| matches!(r, SeriesRef::Sgs(_))),
        ) {
            (true, true) => "fred_alfred+bcb",
            (true, false) => "fred_alfred",
            _ => "bcb",
        };
        resp.source = g.source(providers, false);
        resp.tables.push(
            TableBuilder::new("inputs")
                .text("series", inputs.iter().map(|i| Some(i.0.clone())).collect())
                .text(
                    "freq",
                    inputs
                        .iter()
                        .map(|i| i.1.as_ref().map(|s| s.freq.code().to_owned()))
                        .collect(),
                )
                .num(
                    "points",
                    inputs
                        .iter()
                        .map(|i| i.1.as_ref().map(|s| s.obs.len() as f64))
                        .collect(),
                )
                .text(
                    "first",
                    inputs
                        .iter()
                        .map(|i| i.1.as_ref().and_then(|s| s.obs.first()).map(|o| iso(o.0)))
                        .collect(),
                )
                .text(
                    "last",
                    inputs
                        .iter()
                        .map(|i| i.1.as_ref().and_then(Series::last).map(|o| iso(o.0)))
                        .collect(),
                )
                .num(
                    "last_value",
                    inputs
                        .iter()
                        .map(|i| i.1.as_ref().and_then(Series::last).map(|o| o.1))
                        .collect(),
                )
                .text(
                    "error",
                    inputs.iter().map(|i| i.2.map(str::to_owned)).collect(),
                )
                .build(),
        );
        if data.len() < refs.len() {
            return Ok(resp);
        }
        match eval(&expr, &data) {
            Ok(Val::Ser(s)) => {
                resp.notes.insert("freq".into(), s.freq.code().to_owned());
                resp.notes.insert("points".into(), s.obs.len().to_string());
                if let Some((d, v)) = s.last() {
                    resp.notes.insert("last_date".into(), iso(d));
                    resp.notes.insert("last".into(), fmt_num(Some(v), 4));
                }
                resp.tables.insert(
                    0,
                    TableBuilder::new("series")
                        .text("date", s.obs.iter().map(|o| Some(iso(o.0))).collect())
                        .num("value", s.obs.iter().map(|o| Some(o.1)).collect())
                        .build(),
                );
            }
            Ok(Val::Num(v)) => {
                resp.notes.insert("last".into(), fmt_num(Some(v), 4));
            }
            Err(e) => {
                resp.notes
                    .insert("error".into(), e.0.chars().take(200).collect());
            }
        }
        Ok(resp)
    }
}
