//! `FLOW`: investor and FX flows (PersonalBB `flow.py`).
//!
//! * **B3** (BDI "Participação dos investidores", keyless): month-to-date purchases and
//!   sales per investor type at each bulletin's cut-off (about two sessions behind), the
//!   per-cut-off flows (difference of consecutive month-to-date cut-offs within a month;
//!   the first cut-off of a month is its own month-to-date), and the previous complete
//!   month by market. B3 keeps about one month of bulletins online.
//! * **BCB** contracted FX flow (SGS, US$ million, weekly publication with a lag):
//!   13961 total = 13967 commercial + 13970 financial; 13962 exports, 13966 imports,
//!   13968 / 13969 financial purchases / sales; weekly or monthly sums, 12-month and
//!   year-to-date sums.
//!
//! Params: `freq` (`W` | `M`), `years` (`1Y`…`10Y`, default `2Y`, BCB only).

use std::collections::BTreeMap;
use std::sync::Arc;

use jiff::civil::{Date, Weekday};
use jiff::{Timestamp, ToSpan};
use sentinel_core::shp1::{BoardReq, BoardResp, TableBuilder, INVALID_ARGUMENT};
use sentinel_providers::official::b3_bdi::{
    cutoff_of, month_of, parse_daily, parse_monthly, INVESTORS,
};

use super::{resample_sum, since, trailing_sum, years_param, ytd_sum, Series};
use crate::ingest::source::provider_error_code;
use crate::market::board::n::Agg;
use crate::market::board::{day_ms, fmt_num, param, BoardResult, BoardService};

/// BCB contracted FX flow series: `(SGS code, key)`.
pub const FX_FLOW: [(u32, &str); 7] = [
    (13_961, "total"),
    (13_967, "commercial"),
    (13_970, "financial"),
    (13_962, "exports"),
    (13_966, "imports"),
    (13_968, "fin_buy"),
    (13_969, "fin_sell"),
];
/// Bulletins read back from the last workday.
pub const SESSIONS: usize = 24;

/// Investor rows `(investor, buy R$, sell R$)`.
type Mtd = Vec<(&'static str, f64, f64)>;
/// Monthly rows `(investor, market, value R$, share %)`.
type Monthly = Vec<(&'static str, &'static str, f64, Option<f64>)>;

/// The B3 side of one fetch.
#[derive(Debug, Default, Clone, PartialEq)]
pub struct B3Flow {
    pub workday: Option<Date>,
    /// Month-to-date flows by cut-off date.
    pub cutoffs: BTreeMap<Date, Mtd>,
    /// The previous complete month(s), by `(year, month)`.
    pub months: BTreeMap<(i16, i8), Monthly>,
}

/// One per-cut-off flow: `(cut-off, since, month-to-date start?, [net per investor])`.
pub type DailyFlow = (Date, Date, bool, [Option<f64>; 5]);

/// Per-cut-off flows from month-to-date snapshots.
#[must_use]
pub fn daily_flows(cutoffs: &BTreeMap<Date, Mtd>) -> Vec<DailyFlow> {
    let mut out = Vec::new();
    let mut prev: Option<(&Date, &Mtd)> = None;
    for (d, cur) in cutoffs {
        let same = prev.is_some_and(|(p, _)| p.year() == d.year() && p.month() == d.month());
        let mut nets = [None; 5];
        for (k, (key, _)) in INVESTORS.iter().enumerate() {
            let Some((_, buy, sell)) = cur.iter().find(|r| r.0 == *key) else {
                continue;
            };
            let base = if same {
                prev.and_then(|(_, p)| p.iter().find(|r| r.0 == *key))
            } else {
                None
            };
            let (b0, s0) = base.map_or((0.0, 0.0), |r| (r.1, r.2));
            nets[k] = Some((buy - b0) - (sell - s0));
        }
        let since = match prev {
            Some((p, _)) if same => p.checked_add(1.day()).unwrap_or(*d),
            _ => d.first_of_month(),
        };
        out.push((*d, since, !same, nets));
        prev = Some((d, cur));
    }
    out
}

/// The weekdays from `last` back, `n` of them, oldest first.
fn sessions_back(last: Date, n: usize) -> Vec<Date> {
    let mut out = Vec::new();
    let mut d = last;
    while out.len() < n {
        if !matches!(d.weekday(), Weekday::Saturday | Weekday::Sunday) {
            out.push(d);
        }
        match d.checked_sub(1.day()) {
            Ok(x) => d = x,
            Err(_) => break,
        }
    }
    out.reverse();
    out
}

impl BoardService {
    pub(crate) async fn t_b3_flow(self: &Arc<Self>) -> crate::market::keyed::Snap<B3Flow> {
        let src = self.src.t.bdi.clone();
        self.t
            .bdi
            .get("b3", move || async move {
                let Some(bdi) = src else {
                    return Err(sentinel_core::shp1::NO_SOURCE);
                };
                let e = |e: sentinel_providers::ProviderError| provider_error_code(&e);
                let workday = bdi.workday().await.map_err(e)?;
                let mut flow = B3Flow {
                    workday: Some(workday),
                    ..B3Flow::default()
                };
                let mut failures = 0;
                for day in sessions_back(workday, SESSIONS) {
                    match bdi.table("SharesInvesVolum", day).await {
                        Ok(t) => {
                            let rows = parse_daily(&t);
                            if let (Some(cut), false) = (cutoff_of(&t.texts), rows.is_empty()) {
                                flow.cutoffs.insert(cut, rows);
                            }
                        }
                        Err(_) => failures += 1,
                    }
                }
                if let Ok(t) = bdi.table("SharesInvesVolumMonthly", workday).await {
                    let rows = parse_monthly(&t);
                    if let (Some(m), false) = (month_of(&t.texts, workday), rows.is_empty()) {
                        flow.months.insert(m, rows);
                    }
                }
                if flow.cutoffs.is_empty() && failures > 0 {
                    return Err("SOURCE_ERROR");
                }
                Ok(flow)
            })
            .await
    }

    pub(crate) async fn flow_board(
        self: &Arc<Self>,
        req: &BoardReq,
        as_of: Timestamp,
    ) -> BoardResult {
        let weekly = match param(req, "freq").as_deref() {
            None | Some("W") => true,
            Some("M") => false,
            _ => return Err((INVALID_ARGUMENT, "freq is W or M")),
        };
        let years = years_param(param(req, "years"), 2);
        let start = since(self, years);
        let codes: Vec<u32> = FX_FLOW.iter().map(|f| f.0).collect();
        let (b3, fx) = tokio::join!(self.t_b3_flow(), self.t_sgs_many(&codes, start));
        let mut agg = Agg::default();
        let mut resp = BoardResp::empty(req, crate::market::board::missing("b3+bcb", false));
        let b3v = agg.add(&b3, as_of).cloned();
        if let Some(code) = b3.error {
            resp.notes.insert("b3".into(), code.to_owned());
        }
        let fxv: Vec<Series> = fx
            .iter()
            .map(|s| agg.add(s, as_of).cloned().unwrap_or_default())
            .collect();
        resp.refreshing = agg.refreshing;
        resp.source = agg.source("b3+bcb", false);

        // B3 month to date.
        let flow = b3v.unwrap_or_default();
        if let Some(w) = flow.workday {
            resp.notes.insert("bulletin".into(), w.to_string());
        }
        if let Some((cut, rows)) = flow.cutoffs.iter().next_back() {
            resp.notes.insert("cutoff".into(), cut.to_string());
            let total: f64 = rows.iter().map(|r| r.1 + r.2).sum();
            let mut rows = rows.clone();
            rows.sort_by(|a, b| (b.1 + b.2).total_cmp(&(a.1 + a.2)));
            if let Some(f) = rows.iter().find(|r| r.0 == "foreign") {
                resp.notes
                    .insert("foreign_mtd_net".into(), fmt_num(Some(f.1 - f.2), 0));
            }
            resp.tables.push(
                TableBuilder::new("b3_mtd")
                    .text(
                        "investor",
                        rows.iter().map(|r| Some(r.0.to_owned())).collect(),
                    )
                    .num("buy", rows.iter().map(|r| Some(r.1)).collect())
                    .num("sell", rows.iter().map(|r| Some(r.2)).collect())
                    .num("net", rows.iter().map(|r| Some(r.1 - r.2)).collect())
                    .num(
                        "share",
                        rows.iter()
                            .map(|r| (total > 0.0).then(|| (r.1 + r.2) / total * 100.0))
                            .collect(),
                    )
                    .build(),
            );
        }
        let daily = daily_flows(&flow.cutoffs);
        let mut t = TableBuilder::new("b3_daily")
            .num("date", daily.iter().map(|r| day_ms(r.0)).collect())
            .text(
                "since",
                daily.iter().map(|r| Some(r.1.to_string())).collect(),
            )
            .text(
                "mtd_start",
                daily
                    .iter()
                    .map(|r| Some(if r.2 { "yes" } else { "" }.to_owned()))
                    .collect(),
            );
        for (k, (key, _)) in INVESTORS.iter().enumerate() {
            t = t.num(key, daily.iter().map(|r| r.3[k]).collect());
        }
        resp.tables.push(t.build());
        let mut m_month = Vec::new();
        let mut m_inv = Vec::new();
        let mut m_cash = Vec::new();
        let mut m_cash_share = Vec::new();
        let mut m_total = Vec::new();
        for ((y, m), rows) in &flow.months {
            for (inv, _) in INVESTORS {
                let get = |market: &str| rows.iter().find(|r| r.0 == inv && r.1 == market);
                if get("cash").is_none() && get("total").is_none() {
                    continue;
                }
                m_month.push(Some(format!("{y:04}-{m:02}")));
                m_inv.push(Some(inv.to_owned()));
                m_cash.push(get("cash").map(|r| r.2));
                m_cash_share.push(get("cash").and_then(|r| r.3));
                m_total.push(get("total").map(|r| r.2));
            }
        }
        resp.tables.push(
            TableBuilder::new("b3_month")
                .text("month", m_month)
                .text("investor", m_inv)
                .num("cash", m_cash)
                .num("cash_share", m_cash_share)
                .num("total", m_total)
                .build(),
        );

        // BCB FX flow.
        let mut periods: BTreeMap<Date, [Option<f64>; 7]> = BTreeMap::new();
        for (k, s) in fxv.iter().enumerate() {
            let mut sums = resample_sum(s, weekly);
            if sums.first().is_some_and(|p| p.0 < start) {
                sums.remove(0);
            }
            for (p, v, _) in sums {
                periods.entry(p).or_default()[k] = Some(v);
            }
            let key = FX_FLOW[k].1;
            if let Some((sum, to)) = trailing_sum(s, 365) {
                resp.notes
                    .insert(format!("fx_12m_{key}"), format!("{sum:.0}"));
                if k == 0 {
                    resp.notes.insert("fx_12m_to".into(), to.to_string());
                }
            }
            if k < 3 {
                resp.notes
                    .insert(format!("fx_ytd_{key}"), fmt_num(ytd_sum(s), 0));
            }
        }
        let mut t =
            TableBuilder::new("fx").num("period", periods.keys().map(|d| day_ms(*d)).collect());
        for (k, (_, key)) in FX_FLOW.iter().enumerate() {
            t = t.num(key, periods.values().map(|r| r[k]).collect());
        }
        resp.tables.push(t.build());
        Ok(resp)
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::float_cmp)]
    use super::*;

    #[test]
    fn per_cutoff_flows_difference_within_a_month() {
        let mut c = BTreeMap::new();
        c.insert(Date::constant(2026, 11, 27), vec![("foreign", 100.0, 50.0)]);
        c.insert(Date::constant(2026, 12, 2), vec![("foreign", 10.0, 4.0)]);
        c.insert(Date::constant(2026, 12, 3), vec![("foreign", 30.0, 5.0)]);
        let f = daily_flows(&c);
        assert_eq!(f[0].3[0], Some(50.0));
        assert!(f[1].2);
        assert_eq!(f[1].3[0], Some(6.0));
        assert_eq!(f[2].3[0], Some(19.0));
        assert_eq!(f[2].1, Date::constant(2026, 12, 3));
        let s = sessions_back(Date::constant(2026, 12, 7), 3);
        assert_eq!(
            s,
            vec![
                Date::constant(2026, 12, 3),
                Date::constant(2026, 12, 4),
                Date::constant(2026, 12, 7)
            ]
        );
    }
}
