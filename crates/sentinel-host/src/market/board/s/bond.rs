//! `BOND` (PersonalBB `analytics.ts` BOND / `bonds.py`): prices a Tesouro Nacional bond
//! (LTN, NTN-F, NTN-B, NTN-B Principal, LFT) under DU/252 with the in-house STN engine
//! (`sentinel_core::rates_br`): PU / quote, cash flows with business days, Macaulay and
//! modified duration, DV01 and ±25/50/100 bp scenarios. A price (`price`: PU for LTN /
//! NTN-F, quote % for the others) solves the rate instead. NTN-B / LFT need the VNA for
//! a PU (`vna`; without it the quote % of VNA is shown). Pure calculation, no fetch.
//!
//! Key: the bond type. Params: `maturity` (`YYYY-MM-DD`) or `year`, `rate` (% p.a.),
//! `price`, `settle` (`YYYY-MM-DD`, default the next business day), `vna`.

use std::sync::Arc;

use jiff::civil::Date;
use jiff::Timestamp;
use sentinel_core::rates_br::{price, rate_from_price, settle_after, BondError, BondKind};
use sentinel_core::shp1::{
    BoardReq, BoardResp, IndexRowState, MonitorSourceDto, TableBuilder, INVALID_ARGUMENT,
};

use super::sp_date;
use crate::clock::rfc3339;
use crate::market::board::{fmt_num, param, BoardResult, BoardService};

/// Engine label of the source block.
pub const ENGINE: &str = "engine";

/// The usual maturity of `kind` in `year`.
#[must_use]
pub fn default_maturity(kind: BondKind, year: i16) -> Option<Date> {
    let (m, d) = match kind {
        BondKind::NtnB | BondKind::NtnBP => (if year % 2 == 1 { 5 } else { 8 }, 15),
        BondKind::Lft => (3, 1),
        BondKind::Ltn | BondKind::NtnF => (1, 1),
    };
    Date::new(year, m, d).ok()
}

/// The calculation's source block: live, stamped with the request time.
pub(crate) fn engine_source(at: Timestamp) -> MonitorSourceDto {
    MonitorSourceDto {
        state: IndexRowState::Live,
        reason: None,
        source: Some(ENGINE.to_owned()),
        personal_use: false,
        known_at: Some(rfc3339(at)),
        delay_minutes: None,
    }
}

fn number(req: &BoardReq, name: &str) -> Option<f64> {
    param(req, name).and_then(|v| v.replace(',', ".").parse::<f64>().ok())
}

impl BoardService {
    pub(crate) async fn bond_board(
        self: &Arc<Self>,
        req: &BoardReq,
        as_of: Timestamp,
    ) -> BoardResult {
        let kind = if req.key == "*" {
            BondKind::Ltn
        } else {
            BondKind::parse(&req.key).ok_or((INVALID_ARGUMENT, "unknown bond type"))?
        };
        let now = self.clock.now().min(as_of);
        let today = sp_date(now);
        let maturity = match param(req, "maturity") {
            Some(m) => m
                .parse::<Date>()
                .map_err(|_| (INVALID_ARGUMENT, "bad maturity"))?,
            None => {
                let year = param(req, "year")
                    .and_then(|y| y.parse::<i16>().ok())
                    .unwrap_or(today.year() + 5);
                default_maturity(kind, year).ok_or((INVALID_ARGUMENT, "bad year"))?
            }
        };
        let settle = match param(req, "settle") {
            Some(s) => s
                .parse::<Date>()
                .map_err(|_| (INVALID_ARGUMENT, "bad settle"))?,
            None => settle_after(today, 1).map_err(|_| (INVALID_ARGUMENT, "bad settle"))?,
        };
        let vna = number(req, "vna");
        let err = |e: BondError| match e {
            BondError::Matured => (INVALID_ARGUMENT, "settlement on or after maturity"),
            BondError::Calendar => (INVALID_ARGUMENT, "date outside 1998-2099"),
            BondError::BadNumber => (INVALID_ARGUMENT, "rate or price out of range"),
        };
        let rate = match number(req, "price") {
            Some(p) => rate_from_price(kind, maturity, settle, p).map_err(err)?,
            None => number(req, "rate").unwrap_or(match kind {
                BondKind::NtnB | BondKind::NtnBP => 7.2,
                BondKind::Lft => 0.1,
                _ => 13.5,
            }),
        };
        let p = price(kind, maturity, settle, rate, vna).map_err(err)?;
        let mut resp = BoardResp::empty(req, engine_source(now));
        let n = &mut resp.notes;
        n.insert("kind".into(), kind.code().to_owned());
        n.insert("maturity".into(), maturity.to_string());
        n.insert("settle".into(), settle.to_string());
        n.insert("rate".into(), fmt_num(Some(p.rate), 6));
        n.insert("pu".into(), fmt_num(p.pu, 6));
        n.insert("quote".into(), fmt_num(p.quote, 4));
        n.insert("vna".into(), fmt_num(p.vna, 6));
        n.insert("du".into(), p.du.to_string());
        n.insert("macaulay".into(), fmt_num(Some(p.macaulay), 4));
        n.insert("modified".into(), fmt_num(Some(p.modified), 4));
        n.insert("dv01".into(), fmt_num(Some(p.dv01), 6));
        n.insert(
            "dv01_unit".into(),
            if p.pu.is_some() { "R$" } else { "% of VNA" }.to_owned(),
        );
        n.insert(
            "method".into(),
            "STN rules (rate T-6, DU/252 T-14, PU T-6, quote T-4); duration, DV01 and scenarios on the untruncated value".into(),
        );
        resp.tables.push(
            TableBuilder::new("flows")
                .text(
                    "date",
                    p.flows.iter().map(|f| Some(f.date.to_string())).collect(),
                )
                .num(
                    "du",
                    p.flows.iter().map(|f| Some(f64::from(f.du))).collect(),
                )
                .num("t", p.flows.iter().map(|f| Some(f.t)).collect())
                .num("cf", p.flows.iter().map(|f| Some(f.cf)).collect())
                .num("pv", p.flows.iter().map(|f| Some(f.pv)).collect())
                .build(),
        );
        let base = p
            .scenarios
            .iter()
            .find(|(bp, _)| *bp == 0)
            .map_or(0.0, |s| s.1);
        resp.tables.push(
            TableBuilder::new("scenarios")
                .num(
                    "bp",
                    p.scenarios.iter().map(|s| Some(f64::from(s.0))).collect(),
                )
                .num(
                    "rate",
                    p.scenarios
                        .iter()
                        .map(|s| Some(p.rate + f64::from(s.0) / 100.0))
                        .collect(),
                )
                .num("value", p.scenarios.iter().map(|s| Some(s.1)).collect())
                .num(
                    "chg_pct",
                    p.scenarios
                        .iter()
                        .map(|s| (base > 0.0).then(|| (s.1 / base - 1.0) * 100.0))
                        .collect(),
                )
                .build(),
        );
        Ok(resp)
    }
}
