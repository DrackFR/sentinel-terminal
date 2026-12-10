//! `USD`: the dollar monitor (PersonalBB `usdmon.py`).
//!
//! * the Fed's nominal broad dollar index (FRED `DTWEXBGS`, Jan 2006 = 100; **not** the
//!   ICE DXY) and its advanced (`DTWEXAFEGS`) and emerging (`DTWEXEMEGS`) sub-indices;
//! * USD/BRL PTAX sell (BCB SGS 1) with 21- and 63-day realized volatility (annualised,
//!   percentile in the window);
//! * BCB contracted FX flow (SGS 13961 total = 13967 commercial + 13970 financial,
//!   US$ million, weekly publication with a lag) as weekly or monthly sums, 12-month and
//!   year-to-date sums;
//! * the cupom cambial from B3 DDI futures (brapi Pro settlements; linear 360 rate,
//!   "dirty" against the previous PTAX; "clean ≈" re-based to the session's PTAX:
//!   `(1 + i·DC/360)·PTAX(D)/PTAX(D−1) − 1`, annualised linear 360), interpolated at
//!   30…1080 calendar days, never extrapolated.
//!
//! Params: `years` (`1Y`, `3Y`, `5Y`, `10Y`; default `5Y`), `freq` (`W` | `M`).

use std::collections::BTreeMap;
use std::sync::Arc;

use jiff::civil::Date;
use jiff::Timestamp;
use sentinel_core::fxmath::{log_returns, percentile_rank, realized_vol};
use sentinel_core::shp1::{BoardReq, BoardResp, TableBuilder, INVALID_ARGUMENT};

use super::{
    at_or_before, pct_change, resample_sum, since, today, trailing_sum, years_param, ytd_sum,
    Series,
};
use crate::ingest::source::provider_error_code;
use crate::market::board::n::Agg;
use crate::market::board::{day_ms, fmt_num, param, BoardResult, BoardService};

/// The broad dollar indices: `(FRED id, name)`.
pub const BROAD: [(&str, &str); 3] = [
    ("DTWEXBGS", "Broad dollar (Fed, nominal)"),
    ("DTWEXAFEGS", "Dollar vs advanced economies"),
    ("DTWEXEMEGS", "Dollar vs emerging markets"),
];
/// USD/BRL PTAX sell.
pub const PTAX_USD: u32 = 1;
/// Contracted FX flow: `(SGS code, key)`.
pub const FLOW: [(u32, &str); 3] = [
    (13_961, "total"),
    (13_967, "commercial"),
    (13_970, "financial"),
];
/// Fixed cupom tenors (calendar days).
pub const DDI_TENORS: [i64; 6] = [30, 90, 180, 360, 720, 1_080];

/// One summary row: `(last date, last, 1W, 1M, 3M, YTD, 1Y, percentile)`.
fn summary(s: &[(Date, f64)]) -> (Option<Date>, Option<f64>, [Option<f64>; 5], Option<f64>) {
    let last = s.last().copied();
    let values: Vec<f64> = s.iter().map(|p| p.1).collect();
    (
        last.map(|p| p.0),
        last.map(|p| p.1),
        [
            pct_change(s, Some(7)),
            pct_change(s, Some(30)),
            pct_change(s, Some(91)),
            pct_change(s, None),
            pct_change(s, Some(365)),
        ],
        last.and_then(|p| percentile_rank(&values, p.1)),
    )
}

/// Realized vol lines of a daily series: `(date, value, vol21 %, vol63 %)`.
pub fn vol_lines(s: &[(Date, f64)]) -> Vec<(Date, f64, Option<f64>, Option<f64>)> {
    let closes: Vec<f64> = s.iter().map(|p| p.1).collect();
    let r = log_returns(&closes);
    s.iter()
        .enumerate()
        .map(|(i, (d, v))| {
            let upto = &r[..i.min(r.len())];
            (
                *d,
                *v,
                realized_vol(upto, 21).map(|x| x * 100.0),
                realized_vol(upto, 63).map(|x| x * 100.0),
            )
        })
        .collect()
}

/// A DDI contract's `(days to expiry, dirty rate %, clean ≈ %)`.
pub fn ddi_rate(
    settle: f64,
    is_rate: bool,
    dc: i64,
    ptax: Option<f64>,
    ptax_prev: Option<f64>,
) -> Option<(f64, Option<f64>)> {
    if dc <= 0 {
        return None;
    }
    let dcf = dc as f64;
    let rate = if is_rate || settle < 100.0 {
        settle
    } else {
        (100_000.0 / settle - 1.0) * 360.0 / dcf * 100.0
    };
    let clean = match (ptax, ptax_prev) {
        (Some(p), Some(q)) if q > 0.0 => {
            let f = (1.0 + rate / 100.0 * dcf / 360.0) * p / q - 1.0;
            Some(f * 360.0 / dcf * 100.0)
        }
        _ => None,
    };
    rate.is_finite().then_some((rate, clean))
}

/// Linear interpolation in days between the two contracts around `dc` (never beyond).
pub fn interp(points: &[(i64, f64)], dc: i64) -> Option<f64> {
    let after = points.iter().position(|p| p.0 >= dc)?;
    let (d1, r1) = points[after];
    if d1 == dc {
        return Some(r1);
    }
    let (d0, r0) = points[after.checked_sub(1)?];
    Some(r0 + (r1 - r0) * (dc - d0) as f64 / (d1 - d0) as f64)
}

impl BoardService {
    pub(crate) async fn usd_board(
        self: &Arc<Self>,
        req: &BoardReq,
        as_of: Timestamp,
    ) -> BoardResult {
        let years = years_param(param(req, "years"), 5);
        let weekly = match param(req, "freq").as_deref() {
            None | Some("W") => true,
            Some("M") => false,
            _ => return Err((INVALID_ARGUMENT, "freq is W or M")),
        };
        let start = since(self, years);
        let mut agg = Agg::default();
        let mut resp = BoardResp::empty(req, crate::market::board::missing("bcb", false));
        resp.notes.insert("years".into(), format!("{years}Y"));

        // Broad dollar (FRED), PTAX and the FX flow (SGS), DDI (brapi Pro), in parallel.
        let ids: Vec<&'static str> = BROAD.iter().map(|b| b.0).collect();
        let codes = [PTAX_USD, FLOW[0].0, FLOW[1].0, FLOW[2].0];
        let (fred_snaps, sgs_snaps, ddi) = tokio::join!(
            self.t_fred_many(&ids, start, None),
            self.t_sgs_many(&codes, start),
            self.t_ddi()
        );
        let mut broad: Vec<(usize, Series)> = Vec::new();
        for (i, snap) in fred_snaps.iter().enumerate() {
            if let Some(s) = agg.add(snap, as_of) {
                broad.push((i, s.clone()));
            } else if let (Some(code), 0) = (snap.error, i) {
                resp.notes.insert("fred".into(), code.to_owned());
            }
        }
        let ptax: Series = agg.add(&sgs_snaps[0], as_of).cloned().unwrap_or_default();
        let mut flows: Vec<(&str, Series)> = Vec::new();
        for (snap, (_, key)) in sgs_snaps[1..].iter().zip(FLOW) {
            if let Some(s) = agg.add(snap, as_of) {
                flows.push((key, s.clone()));
            }
        }
        let ddi_rows = match &ddi {
            Ok(snap) => agg.add(snap, as_of).cloned(),
            Err(code) => {
                resp.notes.insert("ddi".into(), (*code).to_owned());
                None
            }
        };
        resp.refreshing = agg.refreshing;
        resp.source = agg.source("bcb+fred", false);

        // Summary.
        let mut ids = Vec::new();
        let mut names = Vec::new();
        let mut dates = Vec::new();
        let mut lasts = Vec::new();
        let mut chg: [Vec<Option<f64>>; 5] = Default::default();
        let mut pctl = Vec::new();
        let mut push = |id: &str, name: &str, s: &[(Date, f64)]| {
            let (d, l, c, p) = summary(s);
            ids.push(Some(id.to_owned()));
            names.push(Some(name.to_owned()));
            dates.push(d.map(|d| d.to_string()));
            lasts.push(l);
            for (k, v) in c.into_iter().enumerate() {
                chg[k].push(v);
            }
            pctl.push(p);
        };
        for (i, s) in &broad {
            push(BROAD[*i].0, BROAD[*i].1, s);
        }
        if !ptax.is_empty() {
            push("PTAX", "USD/BRL PTAX (sell)", &ptax);
        }
        let [c1w, c1m, c3m, cytd, c1y] = chg;
        resp.tables.push(
            TableBuilder::new("summary")
                .text("id", ids)
                .text("name", names)
                .text("date", dates)
                .num("last", lasts)
                .num("chg_1w", c1w)
                .num("chg_1m", c1m)
                .num("chg_3m", c3m)
                .num("chg_ytd", cytd)
                .num("chg_1y", c1y)
                .num("pctl", pctl)
                .build(),
        );

        // History: one row per date of any series.
        let mut by_date: BTreeMap<Date, [Option<f64>; 4]> = BTreeMap::new();
        for (i, s) in &broad {
            for (d, v) in s {
                by_date.entry(*d).or_default()[*i] = Some(*v);
            }
        }
        for (d, v) in &ptax {
            by_date.entry(*d).or_default()[3] = Some(*v);
        }
        let col = |k: usize| by_date.values().map(|r| r[k]).collect::<Vec<_>>();
        resp.tables.push(
            TableBuilder::new("history")
                .num("date", by_date.keys().map(|d| day_ms(*d)).collect())
                .num("broad", col(0))
                .num("afe", col(1))
                .num("eme", col(2))
                .num("ptax", col(3))
                .build(),
        );
        if let Some((_, s)) = broad.iter().find(|(i, _)| *i == 0) {
            if let Some((d, v)) = s.last() {
                resp.notes
                    .insert("broad_last".into(), format!("{v:.2} ({d})"));
            }
        }

        // PTAX volatility.
        let vols = vol_lines(&ptax);
        if let Some((d, v, v21, v63)) = vols.last() {
            resp.notes
                .insert("ptax_last".into(), format!("{v:.4} ({d})"));
            let all21: Vec<f64> = vols.iter().filter_map(|r| r.2).collect();
            resp.notes.insert("vol21".into(), fmt_num(*v21, 1));
            resp.notes.insert("vol63".into(), fmt_num(*v63, 1));
            resp.notes.insert(
                "vol21_pctl".into(),
                fmt_num(v21.and_then(|x| percentile_rank(&all21, x)), 0),
            );
        }
        resp.tables.push(
            TableBuilder::new("vol")
                .num("date", vols.iter().map(|r| day_ms(r.0)).collect())
                .num("ptax", vols.iter().map(|r| Some(r.1)).collect())
                .num("vol21", vols.iter().map(|r| r.2).collect())
                .num("vol63", vols.iter().map(|r| r.3).collect())
                .build(),
        );

        // FX flow.
        let mut periods: BTreeMap<Date, [Option<f64>; 3]> = BTreeMap::new();
        for (k, (_, s)) in flows.iter().enumerate() {
            let mut sums = resample_sum(s, weekly);
            // A first period cut by the start of the window is left out.
            if sums.first().is_some_and(|p| p.0 < start) {
                sums.remove(0);
            }
            for (p, v, _) in sums {
                periods.entry(p).or_default()[k.min(2)] = Some(v);
            }
        }
        let fcol = |k: usize| periods.values().map(|r| r[k]).collect::<Vec<_>>();
        resp.tables.push(
            TableBuilder::new("flow")
                .num("period", periods.keys().map(|d| day_ms(*d)).collect())
                .num("total", fcol(0))
                .num("commercial", fcol(1))
                .num("financial", fcol(2))
                .build(),
        );
        if let Some((_, total)) = flows.iter().find(|(k, _)| *k == "total") {
            if let Some((sum, to)) = trailing_sum(total, 365) {
                resp.notes.insert("flow_12m".into(), format!("{sum:.0}"));
                resp.notes.insert("flow_12m_to".into(), to.to_string());
            }
            resp.notes
                .insert("flow_ytd".into(), fmt_num(ytd_sum(total), 0));
        }

        // Cupom cambial.
        if let Some(rows) = ddi_rows {
            let t = today(self);
            let mut contracts: Vec<(String, Date, i64, f64, Option<f64>)> = Vec::new();
            for c in &rows {
                let (Some(exp), Some(settle)) = (c.expiration, c.settlement_rate.or(c.settlement))
                else {
                    continue;
                };
                let session = c.session.unwrap_or(t);
                let dc = (exp - session).get_days() as i64;
                let is_rate = c.settlement_rate.is_some() || c.quotation.as_deref() == Some("rate");
                let p = at_or_before(&ptax, session);
                let prev = ptax
                    .iter()
                    .rev()
                    .find(|(d, _)| *d < session)
                    .map(|(_, v)| *v);
                if let Some((rate, clean)) = ddi_rate(settle, is_rate, dc, p, prev) {
                    contracts.push((c.symbol.clone(), exp, dc, rate, clean));
                }
            }
            contracts.sort_by_key(|c| c.2);
            let usable: Vec<(i64, f64)> = contracts
                .iter()
                .filter(|c| c.2 >= 30)
                .map(|c| (c.2, c.3))
                .collect();
            let usable_clean: Vec<(i64, f64)> = contracts
                .iter()
                .filter(|c| c.2 >= 30)
                .filter_map(|c| c.4.map(|x| (c.2, x)))
                .collect();
            resp.tables.push(
                TableBuilder::new("ddi")
                    .text(
                        "contract",
                        contracts.iter().map(|c| Some(c.0.clone())).collect(),
                    )
                    .text(
                        "expiry",
                        contracts.iter().map(|c| Some(c.1.to_string())).collect(),
                    )
                    .num("dc", contracts.iter().map(|c| Some(c.2 as f64)).collect())
                    .num("rate", contracts.iter().map(|c| Some(c.3)).collect())
                    .num("clean", contracts.iter().map(|c| c.4).collect())
                    .text(
                        "flag",
                        contracts
                            .iter()
                            .map(|c| (c.2 < 30).then(|| "short".to_owned()))
                            .collect(),
                    )
                    .build(),
            );
            let tenor_rates: Vec<Option<f64>> =
                DDI_TENORS.iter().map(|d| interp(&usable, *d)).collect();
            let tenor_clean: Vec<Option<f64>> = DDI_TENORS
                .iter()
                .map(|d| interp(&usable_clean, *d))
                .collect();
            resp.notes
                .insert("cupom_360".into(), fmt_num(tenor_rates[3], 2));
            resp.notes
                .insert("cupom_360_clean".into(), fmt_num(tenor_clean[3], 2));
            resp.tables.push(
                TableBuilder::new("cupom")
                    .num("dc", DDI_TENORS.iter().map(|d| Some(*d as f64)).collect())
                    .num("rate", tenor_rates)
                    .num("clean", tenor_clean)
                    .build(),
            );
        }
        Ok(resp)
    }

    /// The DDI term structure (brapi Pro), or the reason there is none.
    pub(crate) async fn t_ddi(
        self: &Arc<Self>,
    ) -> Result<
        crate::market::keyed::Snap<Vec<sentinel_providers::brapi::derivs::FutureContract>>,
        &'static str,
    > {
        let client = self.brapi().await?;
        Ok(self
            .t
            .ddi
            .get("DDI", move || async move {
                client
                    .term_structure("DDI")
                    .await
                    .map_err(|e| provider_error_code(&e))
            })
            .await)
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::float_cmp)]
    use super::*;

    #[test]
    fn ddi_rates_and_interpolation() {
        let (r, clean) = ddi_rate(5.0, true, 360, Some(5.5), Some(5.0)).unwrap();
        assert_eq!(r, 5.0);
        assert!((clean.unwrap() - ((1.05 * 1.1) - 1.0) * 100.0).abs() < 1e-9);
        // A PU is turned into a linear rate.
        let (pu_rate, _) = ddi_rate(95_000.0, false, 360, None, None).unwrap();
        assert!((pu_rate - (100_000.0 / 95_000.0 - 1.0) * 100.0).abs() < 1e-9);
        assert_eq!(interp(&[(30, 1.0), (90, 3.0)], 60), Some(2.0));
        assert_eq!(interp(&[(30, 1.0), (90, 3.0)], 120), None);
        assert_eq!(interp(&[(30, 1.0), (90, 3.0)], 10), None);
    }
}
