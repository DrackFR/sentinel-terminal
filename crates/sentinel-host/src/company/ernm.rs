//! `ERNM`: earnings implied move (PersonalBB `earnmove.py`) for B3 stocks — the price of
//! the at-the-money straddle through the next results session against the moves after
//! past results.
//!
//! * Past results: the CVM receipt dates (`filingDate`) of the company's ITR/DFP filings
//!   (brapi quarterly statements). CVM files carry a date without a time, so releases
//!   follow ERN's convention: after the close (`amc`) unless `timing=bmo`; each past row
//!   also shows the move under the other convention.
//!   `amc`: base = close of the last session on or before the release date, day 0 = the
//!   first session after it; `bmo`: base = the last session before it, day 0 = the first
//!   session on or after it. A day 0 more than 6 days after the date is a hole in the
//!   prices and is skipped.
//! * Next results: `date=YYYY-MM-DD`, else an estimate (the same period's filing a year
//!   earlier + 52 weeks), labelled as such.
//! * Implied move: the first listed expiry after day 0; ATM = the listed strike nearest
//!   the spot with a priced call and put (mid of bid/ask, else the last close); implied
//!   move = straddle / spot. Event volatility from the ATM implied vols of the first two
//!   expiries after day 0 ([`sentinel_core::valuation::event_vol`]); expected |move| =
//!   σ_e × √(2/π).

use std::sync::Arc;

use jiff::civil::{Date, Weekday};
use jiff::ToSpan;
use sentinel_core::shp1::{CompanyDataReq, UPSTREAM};
use sentinel_core::valuation as val;
use sentinel_providers::brapi::derivs::{BrapiDerivs, OptionFamily, OptionSeries, BRAPI_V2};

use super::statements::{closes, market, statements};
use super::{fmt_num, num, txt, CompanyService, Table, View, BRAPI};

const SOURCE: &str = "brapi v2 (CVM filings, B3 options)";
const N_DEFAULT: usize = 8;
const N_MAX: usize = 40;
const MAX_GAP_DAYS: i32 = 6;

fn next_session(d: Date) -> Date {
    let mut x = d.saturating_add(1.day());
    while matches!(x.weekday(), Weekday::Saturday | Weekday::Sunday) {
        x = x.saturating_add(1.day());
    }
    x
}

/// `(base date, base close, day-0 date, day-0 close)` of a release under a timing.
fn reaction(px: &[(Date, f64)], release: Date, amc: bool) -> Option<(Date, f64, Date, f64)> {
    let base = px
        .iter()
        .rev()
        .find(|(d, _)| if amc { *d <= release } else { *d < release })?;
    let day0 = px
        .iter()
        .find(|(d, _)| if amc { *d > release } else { *d >= release })?;
    ((day0.0 - release).get_days() <= MAX_GAP_DAYS).then_some((base.0, base.1, day0.0, day0.1))
}

fn mark(s: &OptionSeries) -> Option<f64> {
    match (s.bid, s.ask) {
        (Some(b), Some(a)) if b > 0.0 && a >= b => Some((a + b) / 2.0),
        _ => s.close.or(s.reference).filter(|x| *x > 0.0),
    }
}

/// The ATM strike with both sides priced: `(strike, call, put)`.
fn atm(series: &[OptionSeries], spot: f64) -> Option<(f64, f64, f64)> {
    let mut strikes: Vec<f64> = series.iter().map(|s| s.strike).collect();
    strikes.sort_by(f64::total_cmp);
    strikes.dedup();
    strikes.sort_by(|a, b| (a - spot).abs().total_cmp(&(b - spot).abs()));
    strikes.into_iter().find_map(|k| {
        let side = |call: bool| {
            series
                .iter()
                .filter(|s| s.call == call && (s.strike - k).abs() < 1e-9)
                .find_map(mark)
        };
        Some((k, side(true)?, side(false)?))
    })
}

fn pct_text(x: f64) -> String {
    format!("{}%", fmt_num(x * 100.0, 2))
}

/// `ERNM`.
pub(super) async fn ernm(
    svc: &Arc<CompanyService>,
    req: &CompanyDataReq,
) -> Result<View, &'static str> {
    let client = svc.brapi().await?;
    let ticker = req.symbols[0].clone();
    let today = svc.today_br();
    let amc = req.param("timing") != Some("bmo");
    let n = req
        .param("n")
        .and_then(|x| x.parse::<usize>().ok())
        .map_or(N_DEFAULT, |x| x.clamp(1, N_MAX));
    let quarters = statements(&client, &ticker, "quarterly").await?;
    let mut filed: Vec<Date> = quarterly_dates(&quarters);
    filed.sort();
    filed.dedup();
    let mkt = market(&client, &ticker).await?;
    let daily = closes(&client, &ticker, "5y", "1d").await?;
    if filed.is_empty() && daily.is_empty() {
        return Err(UPSTREAM);
    }
    let mut v = View::new(SOURCE);
    v.title = Some(mkt.name.clone().unwrap_or_else(|| ticker.clone()));

    // Past releases.
    let past: Vec<Date> = filed.iter().copied().filter(|d| *d < today).collect();
    let mut h = Table::new(
        "history",
        "Moves after past results",
        &[
            ("release", "Results filed", "date"),
            ("base", "Base session", "date"),
            ("day0", "Day 0", "date"),
            ("base_close", "Base close", "num"),
            ("day0_close", "Day-0 close", "num"),
            ("move", "Move", "pct"),
            ("move_alt", "Other timing", "pct"),
        ],
    );
    let mut moves: Vec<f64> = Vec::new();
    for r in past.iter().rev().take(n) {
        let Some((b, bc, d0, c0)) = reaction(&daily, *r, amc) else {
            continue;
        };
        let mv = c0 / bc - 1.0;
        moves.push(mv);
        let alt = reaction(&daily, *r, !amc).map(|(_, b2, _, c2)| c2 / b2 - 1.0);
        h.push(&[
            ("release", txt(r.to_string())),
            ("base", txt(b.to_string())),
            ("day0", txt(d0.to_string())),
            ("base_close", num(Some(bc))),
            ("day0_close", num(Some(c0))),
            ("move", num(Some(mv))),
            ("move_alt", num(alt)),
        ]);
    }
    let abs: Vec<f64> = moves.iter().map(|x| x.abs()).collect();
    let mut sorted_abs = abs.clone();
    sorted_abs.sort_by(f64::total_cmp);
    if !moves.is_empty() {
        v.fact("Past releases", moves.len().to_string());
        if let Some(m) = val::mean(&abs) {
            v.fact("Mean |move|", pct_text(m));
        }
        if let Some(m) = val::median(&abs) {
            v.fact("Median |move|", pct_text(m));
        }
        if let Some(m) = val::mean(&moves) {
            v.fact("Mean signed move", pct_text(m));
        }
        let up = moves.iter().filter(|x| **x > 0.0).count() as f64 / moves.len() as f64;
        v.fact("Share up", pct_text(up));
    }

    // Next release.
    let (next, basis) = match req.param("date").and_then(|d| d.parse::<Date>().ok()) {
        Some(d) => (Some(d), "typed"),
        None => (
            filed
                .iter()
                .map(|d| d.saturating_add(364.days()))
                .filter(|d| *d > today)
                .min(),
            "estimated: the same period's filing a year earlier + 52 weeks (not confirmed)",
        ),
    };
    let Some(next) = next else {
        v.note("No next results date: type date=YYYY-MM-DD.");
        v.tables.push(h.done());
        return Ok(v);
    };
    let weekend = matches!(next.weekday(), Weekday::Saturday | Weekday::Sunday);
    let day0 = if amc || weekend {
        next_session(next)
    } else {
        next
    };
    v.fact("Next results", format!("{next} ({basis})"));
    v.fact("Reaction session (day 0)", day0.to_string());

    // Straddle.
    let mut s = Table::new(
        "straddle",
        "At-the-money straddles after day 0",
        &[
            ("expiry", "Expiry", "date"),
            ("strike", "Strike", "num"),
            ("call", "Call", "num"),
            ("put", "Put", "num"),
            ("straddle", "Straddle", "num"),
            ("implied_move", "Implied move", "pct"),
            ("iv", "ATM IV", "pct"),
        ],
    );
    let spot = mkt.price;
    let mut implied: Option<f64> = None;
    if next <= today {
        v.note("The results date is today or past: option prices already include the news, so no implied move is shown.");
    } else if let Some(spot) = spot {
        match straddles(svc, &ticker, day0, spot, today).await {
            Ok(rows) => {
                for (e, k, c, p, iv) in &rows {
                    s.push(&[
                        ("expiry", txt(e.to_string())),
                        ("strike", num(Some(*k))),
                        ("call", num(Some(*c))),
                        ("put", num(Some(*p))),
                        ("straddle", num(Some(c + p))),
                        ("implied_move", num(Some((c + p) / spot))),
                        ("iv", num(*iv)),
                    ]);
                }
                if let Some((e1, _, c, p, iv1)) = rows.first() {
                    let mv = (c + p) / spot;
                    implied = Some(mv);
                    v.fact(
                        "Implied move (straddle / spot)",
                        format!("{} to {e1}", pct_text(mv)),
                    );
                    if let (Some(iv1), Some((e2, _, _, _, Some(iv2)))) = (iv1, rows.get(1)) {
                        let t1 = (*e1 - today).get_days() as f64 / 365.0;
                        let t2 = (*e2 - today).get_days() as f64 / 365.0;
                        if let Some(se) = val::event_vol(*iv1, t1, *iv2, t2) {
                            v.fact("Event-day σ", pct_text(se));
                            v.fact(
                                "Expected |move| (event only)",
                                pct_text(se * (2.0 / std::f64::consts::PI).sqrt()),
                            );
                        }
                    }
                } else {
                    v.note("No listed expiry after day 0 with a priced call and put at the money.");
                }
            }
            Err(code) => v.note(format!(
                "Options unavailable ({code}): brapi lists B3 options on its paid plans."
            )),
        }
    } else {
        v.note("No spot price: no implied move.");
    }
    if let Some(im) = implied {
        if let Some(m) = val::mean(&abs).filter(|m| *m > 0.0) {
            v.fact(
                "Implied / mean past |move|",
                format!("{}x", fmt_num(im / m, 2)),
            );
        }
        if !abs.is_empty() {
            let hits = abs.iter().filter(|x| **x > im).count() as f64 / abs.len() as f64;
            v.fact("Past moves above implied", pct_text(hits));
        }
    }
    v.tables.push(s.done());
    v.tables.push(h.done());
    v.note(format!(
        "Timing {}: base = close of the {}; day 0 = the first session {}. Moves use adjusted daily closes. The straddle prices the whole move to its expiry (event plus ordinary days). Parameters: date, timing=amc|bmo, n.",
        if amc { "after the close (amc)" } else { "before the open (bmo)" },
        if amc { "release session (or the one before)" } else { "session before the release" },
        if amc { "after the release" } else { "on or after the release" },
    ));
    Ok(v)
}

/// Filing dates of the quarterly (ITR) and annual (DFP, its Q4 row) results.
fn quarterly_dates(q: &[super::statements::Year]) -> Vec<Date> {
    q.iter().filter_map(|y| y.filed).collect()
}

/// `(expiry, strike, call, put, ATM IV)` of the first two expiries after `day0`.
async fn straddles(
    svc: &CompanyService,
    ticker: &str,
    day0: Date,
    spot: f64,
    today: Date,
) -> Result<Vec<(Date, f64, f64, f64, Option<f64>)>, &'static str> {
    let gateway = svc
        .src
        .brapi
        .clone()
        .ok_or(sentinel_core::shp1::MISSING_CREDENTIAL)?;
    let token = svc.key(BRAPI).await?;
    let base = svc.src.brapi_base.as_ref().map_or_else(
        || BRAPI_V2.to_owned(),
        |b| format!("{}/v2", b.trim_end_matches('/')),
    );
    let d = BrapiDerivs::new(gateway, token, &base);
    let exps = super::call(d.expirations(OptionFamily::Equity, ticker)).await?;
    let mut out = Vec::new();
    for e in exps.into_iter().filter(|e| *e > day0).take(2) {
        let chain = super::call(d.chain(OptionFamily::Equity, ticker, e)).await?;
        let Some((k, c, p)) = atm(&chain.series, spot) else {
            continue;
        };
        let t = (e - today).get_days() as f64 / 365.0;
        let ivc = crate::market::board::optmath::implied_vol(true, c, spot, k, t, 0.0, 0.0);
        let ivp = crate::market::board::optmath::implied_vol(false, p, spot, k, t, 0.0, 0.0);
        let iv = match (ivc, ivp) {
            (Some(a), Some(b)) => Some((a + b) / 2.0),
            (a, b) => a.or(b),
        };
        out.push((e, k, c, p, iv));
    }
    Ok(out)
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use jiff::civil::date;

    #[test]
    fn reaction_sessions_follow_the_timing() {
        let px = vec![
            (date(2026, 5, 6), 10.0),
            (date(2026, 5, 7), 11.0),
            (date(2026, 5, 8), 12.1),
        ];
        // amc on the 7th: base = 7th, day 0 = 8th.
        let (b, bc, d0, c0) = reaction(&px, date(2026, 5, 7), true).unwrap();
        assert_eq!((b, d0), (date(2026, 5, 7), date(2026, 5, 8)));
        assert!((c0 / bc - 1.1).abs() < 1e-12);
        // bmo: base = 6th, day 0 = 7th.
        let (b, _, d0, _) = reaction(&px, date(2026, 5, 7), false).unwrap();
        assert_eq!((b, d0), (date(2026, 5, 6), date(2026, 5, 7)));
        assert!(reaction(&px, date(2026, 4, 1), true).is_none());
        assert_eq!(next_session(date(2026, 5, 8)), date(2026, 5, 11));
    }
}
