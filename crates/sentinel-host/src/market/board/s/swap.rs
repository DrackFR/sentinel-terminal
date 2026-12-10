//! `SWAP` (PersonalBB `swaps.py`) and the `GC` Brazil curves: B3's DI × pré and DI × IPCA
//! (real) swap rates from the daily Taxas de Mercado para Swaps file, at standard
//! calendar-day tenors (1M … 30Y; a tenor between vertices is flat-forward on business
//! days and flagged), the breakeven `(1 + pré)/(1 + real) − 1`, and the pré changes in
//! bp against the previous session, one week and one month earlier, each read from its
//! own file. Rates % p.a., 252 basis.
//!
//! Keys: `*` the tenor table; `CURVE` every vertex of the latest session (`GC`), with
//! the pré rate one month earlier at the same calendar days.
//!
//! The file has no publication instant: values carry their first-capture time (Rule D3).
//! US swap rates have no free source (ICE left FRED in 2022): `GC US` shows Treasuries.

use std::sync::Arc;

use jiff::civil::Date;
use jiff::{Timestamp, ToSpan};
use sentinel_core::calendar::Anbima;
use sentinel_core::rates_br::{breakeven, rate_at, Vertex};
use sentinel_core::shp1::{BoardReq, BoardResp, TableBuilder, INVALID_ARGUMENT};
use sentinel_providers::official::b3_swap::{SwapSession, B3_SWAP};

use super::sp_date;
use crate::ingest::source::provider_error_code;
use crate::market::board::{missing, source_of, BoardResult, BoardService};

/// `(calendar days, label)`.
pub const TENORS: [(i32, &str); 13] = [
    (30, "1M"),
    (60, "2M"),
    (90, "3M"),
    (180, "6M"),
    (360, "1Y"),
    (720, "2Y"),
    (1080, "3Y"),
    (1800, "5Y"),
    (2520, "7Y"),
    (3600, "10Y"),
    (5400, "15Y"),
    (7200, "20Y"),
    (10800, "30Y"),
];
/// Comparison sessions: `(id, calendar days back)`.
pub const COMPARE: [(&str, i64); 3] = [("1D", 1), ("1W", 7), ("1M", 30)];
/// Business days tried when looking for a published file.
const LOOKBACK: usize = 6;

/// The latest session and its comparison sessions.
#[derive(Debug, Clone)]
pub struct SwapBundle {
    pub now: SwapSession,
    /// `(id, session or None, failure code)` per [`COMPARE`].
    pub compare: Vec<(&'static str, Option<SwapSession>, Option<&'static str>)>,
}

/// The most recent published session on or before `day`; a failed download moves on to
/// the day before unless `strict`.
async fn latest(
    client: &sentinel_providers::official::b3_swap::B3Swap,
    day: Date,
    strict: bool,
) -> Result<Option<SwapSession>, &'static str> {
    let mut d = day;
    let mut tried = 0;
    let mut err = None;
    while tried < LOOKBACK {
        if Anbima::is_business_day(d).unwrap_or(false) {
            tried += 1;
            match client.session(d).await {
                Ok(Some(s)) => return Ok(Some(s)),
                Ok(None) => {}
                Err(e) if strict => return Err(provider_error_code(&e)),
                Err(e) => err = err.or(Some(provider_error_code(&e))),
            }
        }
        d = d.yesterday().map_err(|_| "NO_DATA")?;
    }
    err.map_or(Ok(None), Err)
}

/// `(pré, business days, interpolated, real, breakeven)`.
type Point = (f64, f64, bool, Option<f64>, Option<f64>);

/// Pré, real and breakeven at `dc` of a session.
fn point(s: &SwapSession, dc: i32) -> Option<Point> {
    let (pre, du, interp) = rate_at(&s.pre, dc)?;
    let real = rate_at(&s.real, dc).map(|r| r.0);
    Some((pre, du, interp, real, real.and_then(|r| breakeven(pre, r))))
}

fn pre_at(s: Option<&SwapSession>, dc: i32) -> Option<f64> {
    s.and_then(|s| rate_at(&s.pre, dc)).map(|r| r.0)
}

impl BoardService {
    /// The cached swap bundle (shared by `SWAP`, `GC` and `TERMP`).
    pub(crate) async fn swap_bundle(
        self: &Arc<Self>,
    ) -> Option<crate::market::keyed::Snap<SwapBundle>> {
        let client = self.src.s.swap.clone()?;
        let clock = Arc::clone(&self.clock);
        Some(
            self.s
                .swap
                .get("swap", move || async move {
                    let today = sp_date(clock.now());
                    let now = latest(&client, today, false).await?.ok_or("NO_DATA")?;
                    let mut compare = Vec::new();
                    for (id, back) in COMPARE {
                        let day = now.date.checked_sub(back.days()).unwrap_or(now.date);
                        match latest(&client, day, true).await {
                            Ok(s) => compare.push((id, s, None)),
                            Err(code) => compare.push((id, None, Some(code))),
                        }
                    }
                    Ok(SwapBundle { now, compare })
                })
                .await,
        )
    }

    pub(crate) async fn swap_board(
        self: &Arc<Self>,
        req: &BoardReq,
        as_of: Timestamp,
    ) -> BoardResult {
        let mut resp = BoardResp::empty(req, missing(B3_SWAP, false));
        let key = req.key.to_ascii_uppercase();
        if key != "*" && key != "CURVE" {
            return Err((INVALID_ARGUMENT, "SWAP key is * or CURVE"));
        }
        let Some(snap) = self.swap_bundle().await else {
            return Ok(resp);
        };
        resp.refreshing = snap.refreshing;
        resp.source = source_of(&snap, as_of, B3_SWAP, false);
        let Some((b, _)) = snap.visible(as_of) else {
            return Ok(resp);
        };
        resp.notes.insert("session".into(), b.now.date.to_string());
        resp.notes
            .insert("basis".into(), "% p.a., 252 business days".into());
        resp.notes.insert(
            "source_name".into(),
            "B3 Taxas de Mercado para Swaps (TaxaSwap)".into(),
        );
        for (id, s, err) in &b.compare {
            let k = format!("compare_{}", id.to_ascii_lowercase());
            let v = match (s, err) {
                (Some(s), _) => s.date.to_string(),
                (None, Some(code)) => format!("unavailable ({code})"),
                (None, None) => "no session".to_owned(),
            };
            resp.notes.insert(k, v);
        }
        let cmp = |id: &str| {
            b.compare
                .iter()
                .find(|c| c.0 == id)
                .and_then(|c| c.1.as_ref())
        };
        if key == "CURVE" {
            let pts: &[Vertex] = &b.now.pre;
            let mut cols: [Vec<Option<f64>>; 7] = Default::default();
            for (dc, du, pre) in pts {
                let real = rate_at(&b.now.real, *dc).map(|r| r.0);
                cols[0].push(Some(f64::from(*dc)));
                cols[1].push(Some(f64::from(*du)));
                cols[2].push(Some(f64::from(*du) / 252.0));
                cols[3].push(Some(*pre));
                cols[4].push(real);
                cols[5].push(real.and_then(|r| breakeven(*pre, r)));
                cols[6].push(pre_at(cmp("1M"), *dc));
            }
            let [dc, du, years, pre, real, bei, pre_1m] = cols;
            resp.tables.push(
                TableBuilder::new("curve")
                    .num("dc", dc)
                    .num("du", du)
                    .num("years", years)
                    .num("pre", pre)
                    .num("real", real)
                    .num("bei", bei)
                    .num("pre_1m", pre_1m)
                    .build(),
            );
            return Ok(resp);
        }
        let mut tenor = Vec::new();
        let mut cols: [Vec<Option<f64>>; 9] = Default::default();
        for (dc, label) in TENORS {
            let Some((pre, du, interp, real, bei)) = point(&b.now, dc) else {
                continue;
            };
            tenor.push(Some(label.to_owned()));
            cols[0].push(Some(f64::from(dc)));
            cols[1].push(Some(du.round()));
            cols[2].push(Some(pre));
            cols[3].push(Some(if interp { 1.0 } else { 0.0 }));
            for (i, (id, _)) in COMPARE.iter().enumerate() {
                cols[4 + i].push(pre_at(cmp(id), dc).map(|old| (pre - old) * 100.0));
            }
            cols[7].push(real);
            cols[8].push(bei);
        }
        let [dc, du, pre, interp, d1d, d1w, d1m, real, bei] = cols;
        resp.tables.push(
            TableBuilder::new("tenors")
                .text("tenor", tenor)
                .num("dc", dc)
                .num("du", du)
                .num("pre", pre)
                .num("interp", interp)
                .num("d1d", d1d)
                .num("d1w", d1w)
                .num("d1m", d1m)
                .num("real", real)
                .num("bei", bei)
                .build(),
        );
        Ok(resp)
    }
}
