//! `NOWC`: nowcast of Brazil's IBC-Br (seasonally adjusted, BCB SGS 24364) m/m change
//! from indicators released earlier (PersonalBB `nowcast.py`): industrial production SA
//! (SGS 28503), retail sales volume (1455), heavy-vehicle toll traffic SA (ABCR, 28553)
//! and the formal-job stock (CAGED, 28763). PersonalBB's ONS electric load and Comex Stat
//! export volume are not read (no Sentinel connector yet): the model runs on the four SGS
//! indicators. Param `history` (12–60 months shown, default 24).

use std::sync::Arc;

use jiff::Timestamp;
use sentinel_core::macro_lab::form::SeriesRef;
use sentinel_core::macro_lab::nowc::{nowcast, Indicator};
use sentinel_core::shp1::{BoardReq, BoardResp, TableBuilder};

use super::{iso, Gather};
use crate::market::board::{fmt_num, missing, param, BoardResult, BoardService};

/// `(id, SGS code, label, seasonally adjusted)`.
pub const INDICATORS: [(&str, u32, &str, bool); 4] = [
    ("PIM", 28503, "Industrial production (SA)", true),
    ("RETAIL", 1455, "Retail sales (volume)", false),
    (
        "HEAVY",
        28553,
        "Heavy-vehicle toll traffic (ABCR, SA)",
        true,
    ),
    ("CAGED", 28763, "Formal employment (CAGED)", false),
];
const YEARS: i16 = 15;

impl BoardService {
    pub(crate) async fn nowc_board(
        self: &Arc<Self>,
        req: &BoardReq,
        as_of: Timestamp,
    ) -> BoardResult {
        let history: usize = param(req, "history")
            .and_then(|h| h.parse().ok())
            .unwrap_or(24_usize)
            .clamp(12, 60);
        let mut resp = BoardResp::empty(req, missing("bcb", false));
        let mut sids = vec![SeriesRef::Sgs(super::cycl::IBC_SA)];
        sids.extend(INDICATORS.iter().map(|i| SeriesRef::Sgs(i.1)));
        let snaps = self.u_many(&sids, YEARS, as_of).await;
        let mut g = Gather::default();
        let vals: Vec<Option<Vec<_>>> = snaps.iter().map(|s| g.series(s, as_of)).collect();
        resp.refreshing = g.refreshing;
        resp.source = g.source("bcb", false);
        let Some(Some(target)) = vals.first() else {
            return Ok(resp);
        };
        let inds: Vec<Indicator> = INDICATORS
            .iter()
            .zip(vals.iter().skip(1))
            .filter_map(|((id, _, label, sa), v)| {
                Some(Indicator {
                    id: (*id).to_owned(),
                    label: (*label).to_owned(),
                    levels: v.clone()?,
                    sa: *sa,
                })
            })
            .collect();
        resp.notes
            .insert("indicators".into(), inds.len().to_string());
        let Some(nc) = nowcast(target, &inds, history) else {
            resp.notes.insert(
                "why".into(),
                "too few months where every indicator and the IBC-Br exist".into(),
            );
            return Ok(resp);
        };
        resp.notes.insert("last_print".into(), iso(nc.last_print));
        if let Some(last) = nc.months.iter().rev().find(|m| m.actual.is_none()) {
            resp.notes.insert("nowcast_month".into(), iso(last.date));
            resp.notes.insert("nowcast".into(), fmt_num(last.model, 2));
        }
        if let Some((label, qoq, n)) = &nc.quarter {
            resp.notes.insert("quarter".into(), label.clone());
            resp.notes.insert("quarter_qoq".into(), format!("{qoq:.2}"));
            resp.notes
                .insert("quarter_nowcast_months".into(), n.to_string());
        }
        resp.notes
            .insert("explained".into(), format!("{:.1}", 100.0 * nc.explained));
        resp.notes
            .insert("sigma".into(), format!("{:.3}", nc.sigma));
        resp.notes.insert("n_obs".into(), nc.n_obs.to_string());
        resp.notes.insert(
            "bridge".into(),
            format!(
                "m/m = {:.3} + {:.3}·factor + {:.3}·lag",
                nc.beta[0], nc.beta[1], nc.beta[2]
            ),
        );
        resp.notes
            .insert("rmse_model".into(), fmt_num(nc.rmse_model, 3));
        resp.notes
            .insert("rmse_ar1".into(), fmt_num(nc.rmse_ar1, 3));
        resp.notes
            .insert("rmse_mean".into(), fmt_num(nc.rmse_mean, 3));
        let m = &nc.months;
        resp.tables.push(
            TableBuilder::new("months")
                .text("date", m.iter().map(|r| Some(iso(r.date))).collect())
                .num("actual", m.iter().map(|r| r.actual).collect())
                .num("model", m.iter().map(|r| r.model).collect())
                .num("lo", m.iter().map(|r| r.lo).collect())
                .num("hi", m.iter().map(|r| r.hi).collect())
                .num(
                    "available",
                    m.iter().map(|r| Some(r.available as f64)).collect(),
                )
                .text(
                    "kind",
                    m.iter()
                        .map(|r| {
                            Some(
                                if r.actual.is_some() {
                                    "print"
                                } else {
                                    "nowcast"
                                }
                                .to_owned(),
                            )
                        })
                        .collect(),
                )
                .build(),
        );
        let c = &nc.contributions;
        resp.tables.push(
            TableBuilder::new("contributions")
                .text("date", c.iter().map(|r| Some(iso(r.date))).collect())
                .text("id", c.iter().map(|r| Some(r.id.clone())).collect())
                .text("label", c.iter().map(|r| Some(r.label.clone())).collect())
                .num("growth", c.iter().map(|r| Some(r.growth)).collect())
                .num(
                    "contribution",
                    c.iter().map(|r| Some(r.contribution)).collect(),
                )
                .build(),
        );
        let l = &nc.loadings;
        resp.tables.push(
            TableBuilder::new("loadings")
                .text("id", l.iter().map(|r| Some(r.0.clone())).collect())
                .text("label", l.iter().map(|r| Some(r.1.clone())).collect())
                .num("loading", l.iter().map(|r| Some(r.2)).collect())
                .build(),
        );
        let o = &nc.oos;
        resp.tables.push(
            TableBuilder::new("oos")
                .text("date", o.iter().map(|r| Some(iso(r.date))).collect())
                .num("actual", o.iter().map(|r| Some(r.actual)).collect())
                .num("model", o.iter().map(|r| Some(r.model)).collect())
                .num("ar1", o.iter().map(|r| r.ar1).collect())
                .num("mean", o.iter().map(|r| Some(r.mean)).collect())
                .build(),
        );
        Ok(resp)
    }
}
