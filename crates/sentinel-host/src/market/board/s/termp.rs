//! `TERMP` (PersonalBB `termp.py`): term premia.
//!
//! * `US` (`*`): the Kim-Wright model's term premium (Federal Reserve Board, via FRED,
//!   BYOK key) at 1, 2, 5 and 10 years with the fitted 10-year yield and the implied
//!   expected short-rate path (fitted − premium); percentile rank and z-score over the
//!   window (param `years`: `1`, `2`, `5`, `10`; default 5). The NY Fed ACM model is
//!   published only as a binary spreadsheet and is not read.
//! * `BR`: the B3 swap curve's pré, real (DI × IPCA) and breakeven at 1, 2, 5 and 10
//!   years and the slope over 1 year. Brazil has no published term-premium model and the
//!   Taylor-rule gap needs inputs with no free daily source, so neither is shown.

use std::sync::Arc;

use jiff::civil::Date;
use jiff::{Timestamp, ToSpan};
use sentinel_core::rates_br::{breakeven, last_rank, rate_at};
use sentinel_core::shp1::{BoardReq, BoardResp, TableBuilder, INVALID_ARGUMENT};
use sentinel_providers::official::b3_swap::B3_SWAP;

use super::{sp_date, visible};
use crate::ingest::macro_sync::FRED_ALFRED;
use crate::market::board::{missing, param, source_of, BoardResult, BoardService};

/// `(FRED id, tenor label)` of the Kim-Wright term premium.
pub const KW_PREMIA: [(&str, &str); 4] = [
    ("THREEFYTP1", "1Y"),
    ("THREEFYTP2", "2Y"),
    ("THREEFYTP5", "5Y"),
    ("THREEFYTP10", "10Y"),
];
/// Kim-Wright fitted 10-year zero-coupon yield.
pub const KW_FITTED_10Y: &str = "THREEFY10";
/// `(calendar days, label)` of the Brazilian view.
const BR_TENORS: [(i32, &str); 4] = [(360, "1Y"), (720, "2Y"), (1800, "5Y"), (3600, "10Y")];

impl BoardService {
    pub(crate) async fn termp_board(
        self: &Arc<Self>,
        req: &BoardReq,
        as_of: Timestamp,
    ) -> BoardResult {
        match req.key.to_ascii_uppercase().as_str() {
            "US" | "*" => self.termp_us(req, as_of).await,
            "BR" => self.termp_br(req, as_of).await,
            _ => Err((INVALID_ARGUMENT, "TERMP key is US or BR")),
        }
    }

    async fn termp_us(self: &Arc<Self>, req: &BoardReq, as_of: Timestamp) -> BoardResult {
        let years: i64 = match param(req, "years").as_deref() {
            None => 5,
            Some(y @ ("1" | "2" | "5" | "10")) => y.parse().unwrap_or(5),
            Some(_) => return Err((INVALID_ARGUMENT, "years is 1, 2, 5 or 10")),
        };
        let mut resp = BoardResp::empty(req, missing(FRED_ALFRED, false));
        if self.src.s.fred.is_none() {
            return Ok(resp);
        }
        let today = sp_date(self.clock.now());
        let start = today.checked_sub((years * 12).months()).unwrap_or(today);
        let mut ids: Vec<&'static str> = KW_PREMIA.iter().map(|p| p.0).collect();
        ids.push(KW_FITTED_10Y);
        let snap = self.fred_set(&format!("termp:{years}"), ids, start).await;
        resp.refreshing = snap.refreshing;
        resp.source = source_of(&snap, as_of, FRED_ALFRED, false);
        let Some((set, _)) = snap.visible(as_of) else {
            return Ok(resp);
        };
        let get = |id: &str| -> Vec<(Date, f64)> {
            set.get(id)
                .and_then(|r| r.as_ref().ok())
                .map(|o| visible(o, as_of))
                .unwrap_or_default()
        };
        let premia: Vec<(&str, Vec<(Date, f64)>)> =
            KW_PREMIA.iter().map(|(id, t)| (*t, get(id))).collect();
        let chg = |s: &[(Date, f64)], back: i64| {
            let (d, v) = s.last()?;
            let then = d.checked_sub(back.days()).ok()?;
            s.iter().rev().find(|(x, _)| *x <= then).map(|(_, p)| v - p)
        };
        let ranks: Vec<_> = premia
            .iter()
            .map(|(_, s)| last_rank(&s.iter().map(|p| p.1).collect::<Vec<_>>()))
            .collect();
        resp.tables.push(
            TableBuilder::new("premia")
                .text(
                    "tenor",
                    premia.iter().map(|p| Some(p.0.to_owned())).collect(),
                )
                .text(
                    "date",
                    premia
                        .iter()
                        .map(|p| p.1.last().map(|x| x.0.to_string()))
                        .collect(),
                )
                .num(
                    "premium",
                    premia.iter().map(|p| p.1.last().map(|x| x.1)).collect(),
                )
                .num("chg_1m", premia.iter().map(|p| chg(&p.1, 30)).collect())
                .num("chg_1y", premia.iter().map(|p| chg(&p.1, 365)).collect())
                .num("pctl", ranks.iter().map(|r| r.0).collect())
                .num("z", ranks.iter().map(|r| r.1).collect())
                .build(),
        );
        let fitted = get(KW_FITTED_10Y);
        let tp10 = premia
            .iter()
            .find(|p| p.0 == "10Y")
            .map(|p| p.1.as_slice())
            .unwrap_or(&[]);
        let tp2 = premia
            .iter()
            .find(|p| p.0 == "2Y")
            .map(|p| p.1.as_slice())
            .unwrap_or(&[]);
        let by = |s: &[(Date, f64)]| {
            s.iter()
                .copied()
                .collect::<std::collections::BTreeMap<_, _>>()
        };
        let (f, t10, t2) = (by(&fitted), by(tp10), by(tp2));
        let dates: Vec<Date> = t10.keys().copied().collect();
        if let (Some(y), Some(tp)) = (fitted.last(), tp10.last()) {
            resp.notes
                .insert("fitted_10y".into(), format!("{:.2}", y.1));
            resp.notes
                .insert("expected_10y".into(), format!("{:.2}", y.1 - tp.1));
        }
        resp.notes
            .insert("model".into(), "Kim-Wright (Federal Reserve Board)".into());
        resp.notes
            .insert("not_shown".into(), "ACM (binary spreadsheet only)".into());
        resp.tables.push(
            TableBuilder::new("history")
                .text("date", dates.iter().map(|d| Some(d.to_string())).collect())
                .num("tp10", dates.iter().map(|d| t10.get(d).copied()).collect())
                .num("tp2", dates.iter().map(|d| t2.get(d).copied()).collect())
                .num(
                    "fitted10",
                    dates.iter().map(|d| f.get(d).copied()).collect(),
                )
                .num(
                    "expected10",
                    dates
                        .iter()
                        .map(|d| f.get(d).zip(t10.get(d)).map(|(y, t)| y - t))
                        .collect(),
                )
                .build(),
        );
        Ok(resp)
    }

    async fn termp_br(self: &Arc<Self>, req: &BoardReq, as_of: Timestamp) -> BoardResult {
        let mut resp = BoardResp::empty(req, missing(B3_SWAP, false));
        let Some(snap) = self.swap_bundle().await else {
            return Ok(resp);
        };
        resp.refreshing = snap.refreshing;
        resp.source = source_of(&snap, as_of, B3_SWAP, false);
        let Some((b, _)) = snap.visible(as_of) else {
            return Ok(resp);
        };
        let s = &b.now;
        let pts: Vec<(&str, Option<f64>, Option<f64>)> = BR_TENORS
            .iter()
            .map(|(dc, t)| {
                (
                    *t,
                    rate_at(&s.pre, *dc).map(|r| r.0),
                    rate_at(&s.real, *dc).map(|r| r.0),
                )
            })
            .collect();
        let pre1 = pts.first().and_then(|p| p.1);
        resp.notes.insert("session".into(), s.date.to_string());
        resp.notes.insert(
            "not_shown".into(),
            "term-premium model and Taylor-rule gap (no free source)".into(),
        );
        if let Some(r) = pts.first().and_then(|p| p.2) {
            resp.notes.insert("real_1y".into(), format!("{r:.2}"));
        }
        resp.tables.push(
            TableBuilder::new("curve")
                .text("tenor", pts.iter().map(|p| Some(p.0.to_owned())).collect())
                .num("pre", pts.iter().map(|p| p.1).collect())
                .num("real", pts.iter().map(|p| p.2).collect())
                .num(
                    "breakeven",
                    pts.iter()
                        .map(|p| p.1.zip(p.2).and_then(|(a, b)| breakeven(a, b)))
                        .collect(),
                )
                .num(
                    "slope_vs_1y_bp",
                    pts.iter()
                        .map(|p| p.1.zip(pre1).map(|(a, b)| (a - b) * 100.0))
                        .collect(),
                )
                .build(),
        );
        Ok(resp)
    }
}
