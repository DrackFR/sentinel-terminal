//! `LIQ` GLOBAL: dollar liquidity and money (PersonalBB `liquidity.py`, GLOBAL view).
//!
//! * Fed balance sheet (FRED `WALCL`, US$ million, Wednesday), overnight reverse repo
//!   (`RRPONTSYD`, US$ billion, daily) and the Treasury General Account (`WTREGEN`,
//!   US$ million, Wednesday) → net liquidity = WALCL − RRP − TGA in US$ billion, at the
//!   balance-sheet Wednesdays (RRP on or before that day);
//! * US M2 (`M2SL`, US$ billion, monthly) and Brazil M2 / M4 (BCB SGS 27810 / 27815,
//!   R$ thousand → R$ billion), each with its 12-month growth.
//!
//! Key: `GLOBAL` (or `*`). Params: `years` (`1Y`, `2Y`, `5Y`, `10Y`; default `5Y`).

use std::collections::BTreeMap;
use std::sync::Arc;

use jiff::civil::Date;
use jiff::{Timestamp, ToSpan};
use sentinel_core::shp1::{BoardReq, BoardResp, TableBuilder};

use super::{at_or_before, since, years_param, Series};
use crate::market::board::n::Agg;
use crate::market::board::{day_ms, fmt_num, param, unavailable, BoardResult, BoardService};

/// FRED series of the net-liquidity view.
pub const LIQ_FRED: [&str; 4] = ["WALCL", "RRPONTSYD", "WTREGEN", "M2SL"];
/// BCB SGS M2 and M4 (end of period).
pub const SGS_M2: u32 = 27_810;
pub const SGS_M4: u32 = 27_815;

/// `(date, WALCL, RRP, TGA, net)`.
type NetRow = (Date, f64, Option<f64>, Option<f64>, Option<f64>);

/// Net liquidity rows `(date, walcl, rrp, tga, net)`, US$ billion.
#[must_use]
pub fn net_liquidity(
    walcl: &[(Date, f64)],
    rrp: &[(Date, f64)],
    tga: &[(Date, f64)],
) -> Vec<NetRow> {
    walcl
        .iter()
        .map(|(d, w)| {
            let w = w / 1_000.0;
            let r = at_or_before(rrp, *d);
            let t = at_or_before(tga, *d).map(|x| x / 1_000.0);
            let net = match (r, t) {
                (Some(r), Some(t)) => Some(w - r - t),
                _ => None,
            };
            (*d, w, r, t, net)
        })
        .collect()
}

/// 12-month growth (%) of a monthly series, aligned with it.
#[must_use]
pub fn yoy(s: &[(Date, f64)]) -> Vec<Option<f64>> {
    s.iter()
        .map(|(d, v)| {
            let back = d.checked_sub(12.months()).ok()?;
            let base = s.iter().find(|(x, _)| *x == back).map(|p| p.1)?;
            (base != 0.0).then(|| (v / base - 1.0) * 100.0)
        })
        .collect()
}

fn change(rows: &[NetRow], weeks: usize) -> Option<f64> {
    let last = rows.last()?.4?;
    let i = rows.len().checked_sub(1 + weeks)?;
    Some(last - rows[i].4?)
}

impl BoardService {
    pub(crate) async fn liq_board(
        self: &Arc<Self>,
        req: &BoardReq,
        as_of: Timestamp,
    ) -> BoardResult {
        let mut resp = BoardResp::empty(req, crate::market::board::missing("fred", false));
        let key = req.key.to_ascii_uppercase();
        if key != "*" && key != "GLOBAL" {
            resp.source = unavailable("fred", false, "NOT_COVERED");
            resp.notes.insert(
                "why".into(),
                "Only the GLOBAL view is served (portfolio, B3 and per-ticker liquidity are not built yet).".into(),
            );
            return Ok(resp);
        }
        let years = years_param(param(req, "years"), 5);
        let start = since(self, years + 1);
        resp.notes.insert("years".into(), format!("{years}Y"));
        let (fred, sgs) = tokio::join!(
            self.t_fred_many(&LIQ_FRED, start, None),
            self.t_sgs_many(&[SGS_M2, SGS_M4], start)
        );
        let mut agg = Agg::default();
        let got: Vec<Series> = fred
            .iter()
            .map(|s| agg.add(s, as_of).cloned().unwrap_or_default())
            .collect();
        if let Some(code) = fred[0].error {
            resp.notes.insert("fred".into(), code.to_owned());
        }
        let m2br = agg.add(&sgs[0], as_of).cloned().unwrap_or_default();
        let m4br = agg.add(&sgs[1], as_of).cloned().unwrap_or_default();
        resp.refreshing = agg.refreshing;
        resp.source = agg.source("fred+bcb", false);
        let cut = since(self, years);

        let net: Vec<_> = net_liquidity(&got[0], &got[1], &got[2])
            .into_iter()
            .filter(|r| r.0 >= cut)
            .collect();
        if let Some(last) = net.last() {
            resp.notes.insert("date".into(), last.0.to_string());
            resp.notes.insert("walcl".into(), fmt_num(Some(last.1), 0));
            resp.notes.insert("rrp".into(), fmt_num(last.2, 0));
            resp.notes.insert("tga".into(), fmt_num(last.3, 0));
            resp.notes.insert("net".into(), fmt_num(last.4, 0));
            resp.notes
                .insert("net_chg_4w".into(), fmt_num(change(&net, 4), 0));
            resp.notes
                .insert("net_chg_13w".into(), fmt_num(change(&net, 13), 0));
            resp.notes
                .insert("net_chg_52w".into(), fmt_num(change(&net, 52), 0));
        }
        resp.tables.push(
            TableBuilder::new("net")
                .num("date", net.iter().map(|r| day_ms(r.0)).collect())
                .num("walcl", net.iter().map(|r| Some(r.1)).collect())
                .num("rrp", net.iter().map(|r| r.2).collect())
                .num("tga", net.iter().map(|r| r.3).collect())
                .num("net", net.iter().map(|r| r.4).collect())
                .build(),
        );

        // Money: monthly, Brazil to R$ billion.
        let br = |s: &Series| -> Series { s.iter().map(|(d, v)| (*d, v / 1_000_000.0)).collect() };
        let series = [got[3].clone(), br(&m2br), br(&m4br)];
        let growth: Vec<Vec<Option<f64>>> = series.iter().map(|s| yoy(s)).collect();
        let mut months: BTreeMap<Date, [Option<f64>; 6]> = BTreeMap::new();
        for (k, (s, g)) in series.iter().zip(&growth).enumerate() {
            for ((d, v), y) in s.iter().zip(g) {
                if *d < cut {
                    continue;
                }
                let row = months.entry(d.first_of_month()).or_default();
                row[k * 2] = Some(*v);
                row[k * 2 + 1] = *y;
            }
            if let Some(y) = g.last() {
                let name = ["m2_us_yoy", "m2_br_yoy", "m4_br_yoy"][k];
                resp.notes.insert(name.into(), fmt_num(*y, 1));
            }
        }
        let c = |k: usize| months.values().map(|r| r[k]).collect::<Vec<_>>();
        resp.tables.push(
            TableBuilder::new("money")
                .num("date", months.keys().map(|d| day_ms(*d)).collect())
                .num("m2_us", c(0))
                .num("m2_us_yoy", c(1))
                .num("m2_br", c(2))
                .num("m2_br_yoy", c(3))
                .num("m4_br", c(4))
                .num("m4_br_yoy", c(5))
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
    fn net_liquidity_and_growth() {
        let d = |m: i8, day: i8| Date::constant(2026, m, day);
        let rows = net_liquidity(
            &[(d(12, 2), 6_500_000.0)],
            &[(d(12, 1), 100.0), (d(12, 3), 999.0)],
            &[(d(12, 2), 800_000.0)],
        );
        assert_eq!(rows[0].4, Some(6_500.0 - 100.0 - 800.0));
        let m = vec![
            (Date::constant(2025, 11, 1), 100.0),
            (Date::constant(2026, 11, 1), 104.0),
        ];
        let g = yoy(&m);
        assert_eq!(g[0], None);
        assert!((g[1].unwrap() - 4.0).abs() < 1e-9);
    }
}
