//! `VXC`: the VIX futures term structure (PersonalBB `optionsus.vx_view`) from the CFE's
//! official daily settlements, with the VIX-family index curve (VIX9D, VIX, VIX3M,
//! VIX6M, VIX1Y), contango, the constant-maturity 30-day point (VX30), its 30-day roll
//! and the front–second spread history. A session's settlement is known from the next
//! day (Rule D3); sessions not yet known at `as_of` are left out.
//!
//! Param `months` (3–60, default 12) sets the history length.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use jiff::civil::Date;
use jiff::{Timestamp, ToSpan};
use sentinel_core::calendar::{holidays, CalendarId};
use sentinel_core::shp1::{BoardReq, BoardResp, TableBuilder};
use sentinel_core::ExchangeMic;
use sentinel_providers::official::cboe_vx::{
    known_from, vx_expiries, IndexClose, VxSession, CBOE, VIX_TERM,
};

use super::{day_ms, fmt_num, missing, param, source_of, BoardResult, BoardService};
use crate::ingest::source::provider_error_code;

/// The cached files.
pub struct VxData {
    /// `(expiry, sessions)` ascending by expiry.
    pub contracts: Vec<(Date, Vec<VxSession>)>,
    /// `(symbol, horizon days, closes)`.
    pub indexes: Vec<(String, u32, Vec<IndexClose>)>,
}

fn nyse_holiday(d: Date) -> bool {
    ExchangeMic::parse("XNYS")
        .ok()
        .and_then(|mic| holidays(&CalendarId::Mic(mic), d.year()).ok())
        .is_some_and(|list| list.contains(&d))
}

fn known(d: Date, as_of: Timestamp) -> bool {
    known_from(d).is_some_and(|t| t <= as_of)
}

/// VX30: the 30-day constant-maturity point between the first two contracts.
#[must_use]
pub fn vx30(m1: f64, d1: f64, m2: Option<f64>, d2: Option<f64>) -> Option<f64> {
    if d1 >= 30.0 {
        return Some(m1);
    }
    let (m2, d2) = (m2?, d2?);
    if d2 <= d1 {
        return None;
    }
    let w = (d2 - 30.0) / (d2 - d1);
    Some(w * m1 + (1.0 - w) * m2)
}

impl BoardService {
    pub(crate) async fn vxc_board(
        self: &Arc<Self>,
        req: &BoardReq,
        as_of: Timestamp,
    ) -> BoardResult {
        let mut resp = BoardResp::empty(req, missing(CBOE, false));
        let Some(client) = self.src.cboe.clone() else {
            return Ok(resp);
        };
        let months: i64 = param(req, "months")
            .and_then(|m| m.parse().ok())
            .unwrap_or(12)
            .clamp(3, 60);
        let today = self
            .clock
            .now()
            .to_zoned_datetime(jiff::tz::TimeZone::UTC)
            .date();
        let start = today.checked_sub((months * 31).days()).unwrap_or(today);
        let end = today.checked_add(300.days()).unwrap_or(today);
        let snap = self
            .vx
            .get(&format!("vx:{months}"), move || async move {
                let mut contracts = Vec::new();
                for e in vx_expiries(start, end, &nyse_holiday) {
                    match client.vx(e).await {
                        Ok(Some(rows)) if !rows.is_empty() => contracts.push((e, rows)),
                        Ok(_) => {}
                        Err(err) => return Err(provider_error_code(&err)),
                    }
                }
                if contracts.is_empty() {
                    return Err(sentinel_core::shp1::UPSTREAM);
                }
                let mut indexes = Vec::new();
                for (sym, days) in VIX_TERM {
                    // The curve stands without a missing index.
                    if let Ok(closes) = client.index(sym).await {
                        indexes.push((sym.to_owned(), days, closes));
                    }
                }
                Ok(VxData { contracts, indexes })
            })
            .await;
        resp.refreshing = snap.refreshing;
        resp.source = source_of(&snap, as_of, CBOE, false);
        let Some((data, _)) = snap.visible(as_of) else {
            return Ok(resp);
        };
        // The latest settled session known at `as_of`.
        let Some(on) = data
            .contracts
            .iter()
            .flat_map(|(_, s)| s.iter())
            .filter(|s| s.settle.is_some() && known(s.date, as_of))
            .map(|s| s.date)
            .max()
        else {
            return Ok(resp);
        };
        let settle_on =
            |rows: &[VxSession], d: Date| rows.iter().find(|s| s.date == d).and_then(|s| s.settle);
        let curve: Vec<(Date, &VxSession, Option<f64>)> = data
            .contracts
            .iter()
            .filter(|(e, _)| *e >= on)
            .filter_map(|(e, rows)| {
                let s = rows.iter().find(|s| s.date == on && s.settle.is_some())?;
                let prev = rows
                    .iter()
                    .filter(|x| x.date < on && x.settle.is_some())
                    .max_by_key(|x| x.date)
                    .and_then(|x| x.settle);
                Some((*e, s, prev))
            })
            .collect();
        let days = |e: Date| on.until(e).map(|s| f64::from(s.get_days())).ok();
        let index_on = |sym: &str| {
            data.indexes
                .iter()
                .find(|(s, _, _)| s == sym)
                .and_then(|(_, _, c)| {
                    c.iter()
                        .filter(|(d, _)| *d <= on && known(*d, as_of))
                        .max_by_key(|(d, _)| *d)
                        .copied()
                })
        };
        let spot = index_on("VIX");
        resp.tables.push(
            TableBuilder::new("curve")
                .text(
                    "contract",
                    curve
                        .iter()
                        .map(|(e, _, _)| Some(e.strftime("VX %b %Y").to_string()))
                        .collect(),
                )
                .text(
                    "expiry",
                    curve.iter().map(|(e, _, _)| Some(e.to_string())).collect(),
                )
                .num("days", curve.iter().map(|(e, _, _)| days(*e)).collect())
                .num("settle", curve.iter().map(|(_, s, _)| s.settle).collect())
                .num(
                    "change",
                    curve
                        .iter()
                        .map(|(_, s, p)| Some(s.settle? - (*p)?))
                        .collect(),
                )
                .num("volume", curve.iter().map(|(_, s, _)| s.volume).collect())
                .num(
                    "open_interest",
                    curve.iter().map(|(_, s, _)| s.open_interest).collect(),
                )
                .build(),
        );
        let idx: Vec<(String, u32, Option<IndexClose>)> = data
            .indexes
            .iter()
            .map(|(s, d, _)| (s.clone(), *d, index_on(s)))
            .collect();
        resp.tables.push(
            TableBuilder::new("indexes")
                .text(
                    "symbol",
                    idx.iter().map(|(s, _, _)| Some(s.clone())).collect(),
                )
                .num(
                    "days",
                    idx.iter().map(|(_, d, _)| Some(f64::from(*d))).collect(),
                )
                .num(
                    "close",
                    idx.iter().map(|(_, _, c)| c.map(|x| x.1)).collect(),
                )
                .text(
                    "date",
                    idx.iter()
                        .map(|(_, _, c)| c.map(|x| x.0.to_string()))
                        .collect(),
                )
                .build(),
        );
        // History: front / second by session.
        let sessions: BTreeSet<Date> = data
            .contracts
            .iter()
            .flat_map(|(_, s)| {
                s.iter()
                    .filter(|x| x.settle.is_some() && x.date >= start && known(x.date, as_of))
                    .map(|x| x.date)
            })
            .collect();
        let vix_by: BTreeMap<Date, f64> = data
            .indexes
            .iter()
            .find(|(s, _, _)| s == "VIX")
            .map(|(_, _, c)| c.iter().copied().collect())
            .unwrap_or_default();
        let mut hist: Vec<(Date, f64, Option<f64>, Option<f64>)> = Vec::new();
        for d in sessions {
            let live: Vec<(Date, f64)> = data
                .contracts
                .iter()
                .filter(|(e, _)| *e > d)
                .filter_map(|(e, rows)| Some((*e, settle_on(rows, d)?)))
                .take(2)
                .collect();
            if let Some((_, m1)) = live.first() {
                hist.push((d, *m1, live.get(1).map(|x| x.1), vix_by.get(&d).copied()));
            }
        }
        let cont = |m1: f64, m2: Option<f64>| m2.map(|m2| (m2 / m1 - 1.0) * 100.0);
        resp.tables.push(
            TableBuilder::new("history")
                .num("time_ms", hist.iter().map(|h| day_ms(h.0)).collect())
                .num("m1", hist.iter().map(|h| Some(h.1)).collect())
                .num("m2", hist.iter().map(|h| h.2).collect())
                .num(
                    "spread",
                    hist.iter().map(|h| h.2.map(|m2| m2 - h.1)).collect(),
                )
                .num(
                    "contango_pct",
                    hist.iter().map(|h| cont(h.1, h.2)).collect(),
                )
                .num("vix", hist.iter().map(|h| h.3).collect())
                .build(),
        );
        let n = &mut resp.notes;
        n.insert("as_of".into(), on.to_string());
        if let Some((e1, s1, _)) = curve.first() {
            let m1 = s1.settle.unwrap_or(f64::NAN);
            let second = curve.get(1);
            let m2 = second.and_then(|c| c.1.settle);
            let x30 = vx30(
                m1,
                days(*e1).unwrap_or(0.0),
                m2,
                second.and_then(|c| days(c.0)),
            );
            n.insert("m1".into(), fmt_num(Some(m1), 3));
            n.insert("m2".into(), fmt_num(m2, 3));
            n.insert("contango_pct".into(), fmt_num(cont(m1, m2), 2));
            n.insert(
                "state".into(),
                match m2 {
                    Some(m2) if m2 > m1 => "contango",
                    Some(m2) if m2 < m1 => "backwardation",
                    Some(_) => "flat",
                    None => "—",
                }
                .into(),
            );
            n.insert("vix".into(), fmt_num(spot.map(|s| s.1), 2));
            n.insert(
                "front_premium_pct".into(),
                fmt_num(spot.map(|s| (m1 / s.1 - 1.0) * 100.0), 2),
            );
            n.insert("vx30".into(), fmt_num(x30, 3));
            n.insert(
                "roll30_pct".into(),
                fmt_num(
                    match (x30, spot) {
                        (Some(x), Some(s)) => Some((x / s.1 - 1.0) * 100.0),
                        _ => None,
                    },
                    2,
                ),
            );
        }
        let cs: Vec<f64> = hist.iter().filter_map(|h| cont(h.1, h.2)).collect();
        if !cs.is_empty() {
            n.insert(
                "backwardation_share_pct".into(),
                fmt_num(
                    Some(cs.iter().filter(|c| **c < 0.0).count() as f64 / cs.len() as f64 * 100.0),
                    1,
                ),
            );
        }
        Ok(resp)
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::float_cmp)]
    use super::*;

    #[test]
    fn vx30_interpolates_between_the_first_two() {
        let x = vx30(20.0, 10.0, Some(22.0), Some(40.0)).unwrap();
        assert!((x - (20.0 / 3.0 + 44.0 / 3.0)).abs() < 1e-9);
        assert_eq!(vx30(20.0, 35.0, None, None), Some(20.0));
        assert_eq!(vx30(20.0, 10.0, None, None), None);
    }
}
