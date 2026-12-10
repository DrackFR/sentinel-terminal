//! `FEDM`: New York Fed markets (PersonalBB `fedm.ts`): reference rates with percentiles
//! and volume plus the last 35 SOFR prints (`RATES`), overnight reverse repo results
//! (`RRP`) and SOMA holdings (`SOMA`). Official and keyless; values carry the capture
//! instant. PersonalBB's primary-dealer statistics are not read (no stable public JSON
//! series list): the group is absent.

use std::sync::Arc;

use jiff::Timestamp;
use sentinel_core::shp1::{BoardReq, BoardResp, TableBuilder, INVALID_ARGUMENT, NO_SOURCE};
use sentinel_providers::official::nyfed::NYFED;

use super::{failed, iso, NyData};
use crate::ingest::source::provider_error_code;
use crate::market::board::{BoardResult, BoardService};

/// Groups.
pub const GROUPS: [&str; 3] = ["RATES", "RRP", "SOMA"];

impl BoardService {
    pub(crate) async fn fedm_board(
        self: &Arc<Self>,
        req: &BoardReq,
        as_of: Timestamp,
    ) -> BoardResult {
        let group = if req.key == "*" {
            "RATES".to_owned()
        } else {
            req.key.to_ascii_uppercase()
        };
        if !GROUPS.contains(&group.as_str()) {
            return Err((INVALID_ARGUMENT, "unknown group"));
        }
        let mut resp = BoardResp::empty(req, super::super::missing(NYFED, false));
        let snap = match self.src.u.nyfed.clone() {
            Some(client) => {
                let gr = group.clone();
                self.u
                    .nyfed
                    .get(&format!("fedm:{gr}"), move || async move {
                        let mut d = NyData::default();
                        let e = |e: sentinel_providers::ProviderError| provider_error_code(&e);
                        match gr.as_str() {
                            "RATES" => {
                                d.rates = client.rates_latest().await.map_err(e)?;
                                d.history = client.sofr_last(35).await.map_err(e)?;
                            }
                            "RRP" => d.rrp = client.rrp_last(30).await.map_err(e)?,
                            _ => d.soma = client.soma_summary().await.map_err(e)?,
                        }
                        Ok(d)
                    })
                    .await
            }
            None => failed(NO_SOURCE),
        };
        resp.refreshing = snap.refreshing;
        resp.source = snap.source(as_of, NYFED, false);
        let Some((d, _)) = snap.visible(as_of) else {
            return Ok(resp);
        };
        resp.notes.insert("group".into(), group.clone());
        match group.as_str() {
            "RATES" => {
                let r = &d.rates;
                if let Some(s) = r.iter().find(|x| x.kind == "SOFR") {
                    resp.notes
                        .insert("sofr".into(), super::super::fmt_num(s.rate, 2));
                    resp.notes.insert("date".into(), iso(s.date));
                }
                resp.tables.push(
                    TableBuilder::new("rates")
                        .text("name", r.iter().map(|x| Some(x.kind.clone())).collect())
                        .text("date", r.iter().map(|x| Some(iso(x.date))).collect())
                        .num("rate", r.iter().map(|x| x.rate).collect())
                        .num("p1", r.iter().map(|x| x.p1).collect())
                        .num("p25", r.iter().map(|x| x.p25).collect())
                        .num("p75", r.iter().map(|x| x.p75).collect())
                        .num("p99", r.iter().map(|x| x.p99).collect())
                        .num("volume_bn", r.iter().map(|x| x.volume_bn).collect())
                        .build(),
                );
                let mut h = d.history.clone();
                h.sort_by_key(|x| x.date);
                resp.tables.push(
                    TableBuilder::new("history")
                        .text("date", h.iter().map(|x| Some(iso(x.date))).collect())
                        .num("rate", h.iter().map(|x| x.rate).collect())
                        .num("volume_bn", h.iter().map(|x| x.volume_bn).collect())
                        .build(),
                );
            }
            "RRP" => {
                let r = &d.rrp;
                resp.tables.push(
                    TableBuilder::new("rrp")
                        .text("date", r.iter().map(|x| Some(iso(x.date))).collect())
                        .text("id", r.iter().map(|x| Some(x.id.clone())).collect())
                        .text("term", r.iter().map(|x| x.term.clone()).collect())
                        .text("maturity", r.iter().map(|x| x.maturity.map(iso)).collect())
                        .num("award_rate", r.iter().map(|x| x.award_rate).collect())
                        .num("submitted_bn", r.iter().map(|x| x.submitted_bn).collect())
                        .num("accepted_bn", r.iter().map(|x| x.accepted_bn).collect())
                        .num(
                            "counterparties",
                            r.iter().map(|x| x.counterparties).collect(),
                        )
                        .build(),
                );
            }
            _ => {
                let r = &d.soma;
                resp.tables.push(
                    TableBuilder::new("soma")
                        .text("date", r.iter().map(|x| Some(iso(x.date))).collect())
                        .num("total", r.iter().map(|x| x.total).collect())
                        .num("bills", r.iter().map(|x| x.bills).collect())
                        .num("notesbonds", r.iter().map(|x| x.notesbonds).collect())
                        .num("tips", r.iter().map(|x| x.tips).collect())
                        .num("frn", r.iter().map(|x| x.frn).collect())
                        .num("agencies", r.iter().map(|x| x.agencies).collect())
                        .num("mbs", r.iter().map(|x| x.mbs).collect())
                        .num("cmbs", r.iter().map(|x| x.cmbs).collect())
                        .build(),
                );
            }
        }
        Ok(resp)
    }
}
