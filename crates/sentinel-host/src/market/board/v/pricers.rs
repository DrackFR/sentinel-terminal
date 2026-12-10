//! `YASQ`, `CDSW` and `SWPM` (PersonalBB `pricing.ts` / `pricing.py`): calculators the
//! user types a trade into, priced by the pure engines of `sentinel_core::pricing` on a
//! curve the host already holds:
//!
//! * `PRE`: the B3 swap DI × pré curve of the latest session (the `SWAP` / `GC` cache);
//! * `UST`: the FRED Treasury constant-maturity par curve (BYOK), bootstrapped to zeros;
//! * `FLAT`: a typed flat rate (`rate`, % p.a., annual effective).
//!
//! Every answer names its curve (source, date, knots) and is a theoretical value, never
//! a dealer quote. Rule D3: the curve's own capture / vintage is filtered by `as_of`.

use std::sync::Arc;

use jiff::civil::Date;
use jiff::{Timestamp, ToSpan};
use sentinel_core::pricing::bond::{br_value, BondValue, BrQuote, UsBond, UsQuote};
use sentinel_core::pricing::cds::{self, CdsQuote, CdsTrade};
use sentinel_core::pricing::curve::ZeroCurve;
use sentinel_core::pricing::swap::{di_pre, ois, SwapValue};
use sentinel_core::pricing::{add_months, add_weekdays, PricingError};
use sentinel_core::rates_br::{settle_after, BondKind, Vertex};
use sentinel_core::shp1::{BoardReq, BoardResp, MonitorSourceDto, TableBuilder, INVALID_ARGUMENT};
use sentinel_providers::official::b3_swap::B3_SWAP;

use crate::ingest::macro_sync::FRED_ALFRED;
use crate::market::board::s::bond::engine_source;
use crate::market::board::s::{sp_date, visible};
use crate::market::board::{fmt_num, missing, param, source_of, BoardResult, BoardService};
use crate::market::rates::UST_FRED;

/// A curve a pricer runs on.
pub(crate) enum PriceCurve {
    /// The B3 pré curve: session date and vertices.
    Pre { date: Date, pre: Vec<Vertex> },
    /// A zero curve (Act/365 from its date).
    Zero {
        date: Date,
        curve: ZeroCurve,
        name: &'static str,
    },
}

/// A loaded curve with its source block (`None` = not available yet / at all).
pub(crate) struct Loaded {
    pub(crate) source: MonitorSourceDto,
    pub(crate) refreshing: bool,
    pub(crate) curve: Option<PriceCurve>,
}

fn number(req: &BoardReq, name: &str) -> Option<f64> {
    param(req, name).and_then(|v| v.replace(',', ".").parse::<f64>().ok())
}

fn date_param(req: &BoardReq, name: &str) -> Result<Option<Date>, (&'static str, &'static str)> {
    param(req, name)
        .map(|v| {
            v.parse::<Date>()
                .map_err(|_| (INVALID_ARGUMENT, "bad date"))
        })
        .transpose()
}

fn pricing_err(e: PricingError) -> (&'static str, &'static str) {
    match e {
        PricingError::BadInput(what) => (INVALID_ARGUMENT, what),
        PricingError::Calendar => (INVALID_ARGUMENT, "date outside the calendar"),
        PricingError::OutsideCurve => (INVALID_ARGUMENT, "maturity beyond the curve"),
        PricingError::NoSolution => (INVALID_ARGUMENT, "no solution for these inputs"),
    }
}

fn opt_iso(d: Date) -> Option<String> {
    Some(d.to_string())
}

impl BoardService {
    /// The curve named by `curve` (`PRE`, `UST`, `FLAT`), `default` when absent.
    pub(crate) async fn price_curve(
        self: &Arc<Self>,
        req: &BoardReq,
        default: &str,
        as_of: Timestamp,
    ) -> Result<Loaded, (&'static str, &'static str)> {
        let name = param(req, "curve").unwrap_or_else(|| default.to_owned());
        let now = self.clock.now().min(as_of);
        match name.as_str() {
            "FLAT" => {
                let rate = number(req, "rate").unwrap_or(4.0);
                let curve = ZeroCurve::flat(rate / 100.0)
                    .ok_or((INVALID_ARGUMENT, "flat rate out of range"))?;
                Ok(Loaded {
                    source: engine_source(now),
                    refreshing: false,
                    curve: Some(PriceCurve::Zero {
                        date: sp_date(now),
                        curve,
                        name: "FLAT",
                    }),
                })
            }
            "PRE" => {
                let Some(snap) = self.swap_bundle().await else {
                    return Ok(Loaded {
                        source: missing(B3_SWAP, false),
                        refreshing: false,
                        curve: None,
                    });
                };
                let curve = snap.visible(as_of).map(|(b, _)| PriceCurve::Pre {
                    date: b.now.date,
                    pre: b.now.pre.clone(),
                });
                Ok(Loaded {
                    source: source_of(&snap, as_of, B3_SWAP, false),
                    refreshing: snap.refreshing,
                    curve,
                })
            }
            "UST" => {
                if self.src.s.fred.is_none() {
                    return Ok(Loaded {
                        source: missing(FRED_ALFRED, false),
                        refreshing: false,
                        curve: None,
                    });
                }
                let today = sp_date(self.clock.now());
                let start = today.checked_sub(30.days()).unwrap_or(today);
                let ids: Vec<&'static str> = UST_FRED.iter().map(|p| p.1).collect();
                let snap = self.fred_set("pricing:ust", ids, start).await;
                let curve = snap.visible(as_of).and_then(|(set, _)| {
                    let mut date: Option<Date> = None;
                    let par: Vec<(f64, f64)> = UST_FRED
                        .iter()
                        .filter_map(|(_, id, years)| {
                            let obs = set.get(*id)?.as_ref().ok()?;
                            let (d, v) = *visible(obs, as_of).last()?;
                            date = Some(date.map_or(d, |x: Date| x.max(d)));
                            Some((*years, v / 100.0))
                        })
                        .collect();
                    Some(PriceCurve::Zero {
                        date: date?,
                        curve: ZeroCurve::from_par_semiannual(&par)?,
                        name: "UST",
                    })
                });
                Ok(Loaded {
                    source: source_of(&snap, as_of, FRED_ALFRED, false),
                    refreshing: snap.refreshing,
                    curve,
                })
            }
            _ => Err((INVALID_ARGUMENT, "curve is PRE, UST or FLAT")),
        }
    }

    /// `YASQ`: bond theoretical value. Key `US`, `LTN` or `NTN-F` (`*` = LTN).
    pub(crate) async fn yasq_board(
        self: &Arc<Self>,
        req: &BoardReq,
        as_of: Timestamp,
    ) -> BoardResult {
        let key = req.key.to_ascii_uppercase();
        let us = key == "US";
        let kind = if us || key == "*" {
            BondKind::Ltn
        } else {
            BondKind::parse(&key)
                .filter(|k| matches!(k, BondKind::Ltn | BondKind::NtnF))
                .ok_or((INVALID_ARGUMENT, "YASQ key is US, LTN or NTN-F"))?
        };
        let loaded = self
            .price_curve(req, if us { "UST" } else { "PRE" }, as_of)
            .await?;
        let mut resp = BoardResp::empty(req, loaded.source.clone());
        resp.refreshing = loaded.refreshing;
        let Some(curve) = loaded.curve else {
            return Ok(resp);
        };
        let today = sp_date(self.clock.now().min(as_of));
        let value: BondValue;
        let (maturity, settle);
        match (&curve, us) {
            (PriceCurve::Zero { curve: zc, .. }, true) => {
                settle = date_param(req, "settle")?.unwrap_or_else(|| add_weekdays(today, 1));
                maturity = date_param(req, "maturity")?
                    .or_else(|| add_months(settle, 60))
                    .ok_or((INVALID_ARGUMENT, "bad maturity"))?;
                let freq = number(req, "freq").map_or(2, |f| f as i32);
                let bond = UsBond {
                    settle,
                    maturity,
                    coupon: number(req, "coupon").unwrap_or(4.5) / 100.0,
                    freq,
                };
                let quote = match (number(req, "price"), number(req, "ytm")) {
                    (Some(p), _) => UsQuote::Price(p),
                    (None, Some(y)) => UsQuote::Yield(y / 100.0),
                    (None, None) => UsQuote::Price(100.0),
                };
                value = bond.value(quote, zc).map_err(pricing_err)?;
                resp.notes
                    .insert("coupon".into(), fmt_num(Some(bond.coupon * 100.0), 4));
                resp.notes.insert("freq".into(), freq.to_string());
            }
            (PriceCurve::Pre { date, pre }, false) => {
                settle = match date_param(req, "settle")? {
                    Some(s) => s,
                    None => settle_after(*date, 0).map_err(|_| (INVALID_ARGUMENT, "bad settle"))?,
                };
                maturity = match date_param(req, "maturity")? {
                    Some(m) => m,
                    None => Date::new(today.year() + 5, 1, 1)
                        .map_err(|_| (INVALID_ARGUMENT, "bad maturity"))?,
                };
                let quote = match (number(req, "pu"), number(req, "rate")) {
                    (Some(p), _) => BrQuote::Pu(p),
                    (None, Some(r)) => BrQuote::Rate(r),
                    (None, None) => {
                        // No market quote: the curve's own rate at maturity (spread 0).
                        let dc = sentinel_core::pricing::days(*date, maturity);
                        let r = sentinel_core::rates_br::rate_at(pre, dc)
                            .ok_or((INVALID_ARGUMENT, "maturity beyond the curve"))?;
                        BrQuote::Rate(r.0)
                    }
                };
                value = br_value(kind, maturity, settle, quote, *date, pre).map_err(pricing_err)?;
            }
            _ => {
                return Err((
                    INVALID_ARGUMENT,
                    "US bonds take UST or FLAT; LTN / NTN-F take PRE",
                ))
            }
        }
        let n = &mut resp.notes;
        n.insert("market".into(), if us { "US" } else { "BR" }.into());
        n.insert(
            "kind".into(),
            if us {
                "US fixed coupon".into()
            } else {
                kind.code().to_owned()
            },
        );
        n.insert("maturity".into(), maturity.to_string());
        n.insert("settle".into(), settle.to_string());
        n.insert("clean".into(), fmt_num(Some(value.clean), 6));
        n.insert("dirty".into(), fmt_num(Some(value.dirty), 6));
        n.insert("accrued".into(), fmt_num(Some(value.accrued), 6));
        n.insert("ytm".into(), fmt_num(Some(value.ytm * 100.0), 4));
        n.insert(
            "theoretical_clean".into(),
            fmt_num(Some(value.theoretical_clean), 6),
        );
        n.insert(
            "theoretical_ytm".into(),
            fmt_num(Some(value.theoretical_ytm * 100.0), 4),
        );
        n.insert("z_spread_bp".into(), fmt_num(Some(value.z_spread_bp), 2));
        n.insert(
            "modified_duration".into(),
            fmt_num(Some(value.modified_duration), 4),
        );
        n.insert(
            "macaulay_duration".into(),
            fmt_num(Some(value.macaulay_duration), 4),
        );
        n.insert("convexity".into(), fmt_num(Some(value.convexity), 4));
        n.insert("dv01".into(), fmt_num(Some(value.dv01), 6));
        n.insert(
            "price_unit".into(),
            if us {
                "% of face"
            } else {
                "PU, R$ per 1,000 face"
            }
            .into(),
        );
        n.insert(
            "method".into(),
            if us {
                "street yield (fractional first period); curve Act/365, continuous Z-spread"
            } else {
                "STN DU/252 flows on the B3 pré curve (flat-forward); Z-spread added to the curve's annual rates"
            }
            .into(),
        );
        n.insert(
            "label".into(),
            "theoretical value, not a dealer quote (not BVAL)".into(),
        );
        let time_name = if us { "years" } else { "du" };
        resp.tables.push(
            TableBuilder::new("flows")
                .text(
                    "date",
                    value.flows.iter().map(|f| opt_iso(f.date)).collect(),
                )
                .num(
                    time_name,
                    value.flows.iter().map(|f| Some(f.time)).collect(),
                )
                .num(
                    "amount",
                    value.flows.iter().map(|f| Some(f.amount)).collect(),
                )
                .num(
                    "curve_rate",
                    value
                        .flows
                        .iter()
                        .map(|f| Some(f.curve_rate * 100.0))
                        .collect(),
                )
                .num("df", value.flows.iter().map(|f| Some(f.df)).collect())
                .num("pv", value.flows.iter().map(|f| Some(f.pv)).collect())
                .build(),
        );
        curve_notes(&mut resp, &curve);
        Ok(resp)
    }

    /// `CDSW`: CDS on the ISDA standard conventions. Key `*`.
    pub(crate) async fn cdsw_board(
        self: &Arc<Self>,
        req: &BoardReq,
        as_of: Timestamp,
    ) -> BoardResult {
        let quote = match (number(req, "spread_bp"), number(req, "upfront_pct")) {
            (Some(s), _) => CdsQuote::SpreadBp(s),
            (None, Some(u)) => CdsQuote::UpfrontPct(u),
            (None, None) => CdsQuote::SpreadBp(150.0),
        };
        let loaded = self.price_curve(req, "UST", as_of).await?;
        let mut resp = BoardResp::empty(req, loaded.source.clone());
        resp.refreshing = loaded.refreshing;
        let Some(curve) = loaded.curve else {
            return Ok(resp);
        };
        let PriceCurve::Zero {
            date, curve: zc, ..
        } = &curve
        else {
            return Err((INVALID_ARGUMENT, "CDSW takes UST or FLAT"));
        };
        let trade = date_param(req, "trade")?.unwrap_or(*date);
        let t = CdsTrade {
            trade,
            tenor_years: number(req, "tenor").map_or(5, |x| x as i32),
            coupon_bp: number(req, "coupon_bp").unwrap_or(100.0),
            recovery: number(req, "recovery").unwrap_or(cds::RECOVERY_DEFAULT),
            notional: number(req, "notional").unwrap_or(10_000_000.0),
            buy: param(req, "side").as_deref() != Some("SELL"),
        };
        let p = cds::price(&t, quote, zc).map_err(pricing_err)?;
        let n = &mut resp.notes;
        let ins = |n: &mut std::collections::BTreeMap<String, String>,
                   k: &str,
                   v: Option<f64>,
                   dp: usize| {
            n.insert(k.to_owned(), fmt_num(v, dp));
        };
        n.insert(
            "side".into(),
            if t.buy {
                "buy protection"
            } else {
                "sell protection"
            }
            .into(),
        );
        n.insert("trade_date".into(), trade.to_string());
        n.insert("maturity".into(), p.maturity.to_string());
        n.insert("accrual_start".into(), p.accrual_start.to_string());
        n.insert("step_in".into(), p.step_in.to_string());
        n.insert("cash_settle".into(), p.cash_settle.to_string());
        n.insert("accrued_days".into(), p.accrued_days.to_string());
        ins(n, "coupon_bp", Some(t.coupon_bp), 0);
        ins(n, "recovery", Some(t.recovery), 2);
        ins(n, "notional", Some(t.notional), 0);
        ins(n, "quoted_spread_bp", Some(p.quoted_spread_bp), 2);
        ins(n, "par_spread_bp", Some(p.par_spread_bp), 2);
        ins(n, "upfront_pct", Some(p.upfront_pct), 4);
        ins(n, "upfront_amount", Some(p.upfront_amount), 2);
        ins(n, "clean_price", Some(p.clean_price), 4);
        ins(n, "accrued_amount", Some(p.accrued_amount), 2);
        ins(n, "cash_settlement", Some(p.cash_settlement), 2);
        ins(n, "hazard_rate", Some(p.hazard_rate * 100.0), 4);
        ins(n, "credit_triangle", Some(p.credit_triangle * 100.0), 4);
        ins(
            n,
            "default_prob_maturity",
            Some(p.default_prob_maturity * 100.0),
            2,
        );
        ins(n, "rpv01", Some(p.rpv01), 2);
        ins(n, "cs01", Some(p.cs01), 2);
        ins(n, "ir01", Some(p.ir01), 2);
        ins(n, "jump_to_default", Some(p.jump_to_default), 2);
        n.insert(
            "model".into(),
            "ISDA standard conventions, flat hazard calibrated to the quoted spread; weekly protection integration, mid-period accrual on default".into(),
        );
        n.insert(
            "label".into(),
            "spread typed by the user (or a proxy): not a dealer quote; the ISDA model's IBOR/OIS curve is replaced by the curve below".into(),
        );
        resp.tables.push(
            TableBuilder::new("years")
                .num(
                    "year",
                    p.years.iter().map(|y| Some(f64::from(y.year))).collect(),
                )
                .text("date", p.years.iter().map(|y| opt_iso(y.date)).collect())
                .num(
                    "survival",
                    p.years.iter().map(|y| Some(y.survival * 100.0)).collect(),
                )
                .num(
                    "default_cum",
                    p.years
                        .iter()
                        .map(|y| Some(y.default_cum * 100.0))
                        .collect(),
                )
                .num(
                    "default_marginal",
                    p.years
                        .iter()
                        .map(|y| Some(y.default_marginal * 100.0))
                        .collect(),
                )
                .num("df", p.years.iter().map(|y| Some(y.df)).collect())
                .build(),
        );
        curve_notes(&mut resp, &curve);
        Ok(resp)
    }

    /// `SWPM`: swap valuation. Key `DIPRE` (`*`) or `SOFR`.
    pub(crate) async fn swpm_board(
        self: &Arc<Self>,
        req: &BoardReq,
        as_of: Timestamp,
    ) -> BoardResult {
        let key = req.key.to_ascii_uppercase();
        let sofr = match key.as_str() {
            "*" | "DIPRE" => false,
            "SOFR" | "OIS" => true,
            _ => return Err((INVALID_ARGUMENT, "SWPM key is DIPRE or SOFR")),
        };
        let loaded = self
            .price_curve(req, if sofr { "UST" } else { "PRE" }, as_of)
            .await?;
        let mut resp = BoardResp::empty(req, loaded.source.clone());
        resp.refreshing = loaded.refreshing;
        let Some(curve) = loaded.curve else {
            return Ok(resp);
        };
        let notional = number(req, "notional").unwrap_or(10_000_000.0);
        let fixed = number(req, "fixed").map(|f| f / 100.0);
        let pay = !param(req, "side").is_some_and(|s| s.starts_with("REC"));
        let v: SwapValue = match (&curve, sofr) {
            (PriceCurve::Pre { date, pre }, false) => {
                let maturity = match date_param(req, "maturity")? {
                    Some(m) => m,
                    None => add_months(*date, 24).ok_or((INVALID_ARGUMENT, "bad maturity"))?,
                };
                di_pre(*date, pre, maturity, notional, fixed, pay).map_err(pricing_err)?
            }
            (
                PriceCurve::Zero {
                    date, curve: zc, ..
                },
                true,
            ) => {
                let months = (number(req, "tenor").unwrap_or(5.0) * 12.0).round() as i32;
                ois(*date, zc, months, notional, fixed, pay).map_err(pricing_err)?
            }
            _ => return Err((INVALID_ARGUMENT, "DIPRE takes PRE; SOFR takes UST or FLAT")),
        };
        let n = &mut resp.notes;
        n.insert(
            "type".into(),
            if sofr { "SOFR OIS" } else { "DI × pré" }.into(),
        );
        n.insert(
            "side".into(),
            if pay { "pay fixed" } else { "receive fixed" }.into(),
        );
        n.insert("notional".into(), fmt_num(Some(notional), 0));
        n.insert("start".into(), v.start.to_string());
        n.insert("maturity".into(), v.maturity.to_string());
        if let Some(du) = v.du {
            n.insert("du".into(), du.to_string());
        }
        n.insert("fixed_rate".into(), fmt_num(Some(v.fixed_rate * 100.0), 4));
        n.insert("par_rate".into(), fmt_num(Some(v.par_rate * 100.0), 4));
        n.insert("pv".into(), fmt_num(Some(v.pv), 2));
        n.insert("dv01".into(), fmt_num(Some(v.dv01), 2));
        n.insert("fixed_leg_pv".into(), fmt_num(Some(v.fixed_leg_pv), 2));
        n.insert("float_leg_pv".into(), fmt_num(Some(v.float_leg_pv), 2));
        n.insert("df_maturity".into(), fmt_num(Some(v.df_maturity), 6));
        n.insert(
            "method".into(),
            if sofr {
                "annual Act/360 periods, T+2 start, compounded overnight projected and discounted on one curve (no free SOFR OIS curve)"
            } else {
                "B3 convention: one exchange at maturity, DU/252 (ANBIMA), DI projected and discounted on the pré curve; DV01 = +1 bp on every vertex"
            }
            .into(),
        );
        resp.tables.push(
            TableBuilder::new("flows")
                .text("date", v.flows.iter().map(|f| opt_iso(f.date)).collect())
                .text(
                    "leg",
                    v.flows.iter().map(|f| Some(f.leg.to_owned())).collect(),
                )
                .num("accrual", v.flows.iter().map(|f| f.accrual).collect())
                .num(
                    "rate",
                    v.flows.iter().map(|f| f.rate.map(|r| r * 100.0)).collect(),
                )
                .num("amount", v.flows.iter().map(|f| Some(f.amount)).collect())
                .num("df", v.flows.iter().map(|f| Some(f.df)).collect())
                .num("pv", v.flows.iter().map(|f| Some(f.pv)).collect())
                .build(),
        );
        curve_notes(&mut resp, &curve);
        Ok(resp)
    }
}

/// Curve notes and the `curve` table (`t` in years, rate % p.a. annual effective).
fn curve_notes(resp: &mut BoardResp, curve: &PriceCurve) {
    let (name, date, rows): (&str, Date, Vec<(f64, f64)>) = match curve {
        PriceCurve::Pre { date, pre } => (
            "PRE (B3 DI × pré swaps)",
            *date,
            pre.iter()
                .map(|(_, du, r)| (f64::from(*du) / 252.0, *r))
                .collect(),
        ),
        PriceCurve::Zero { date, curve, name } => (
            if *name == "UST" {
                "UST (FRED constant maturities, bootstrapped)"
            } else {
                "FLAT (typed rate)"
            },
            *date,
            curve
                .points()
                .iter()
                .map(|(t, z)| (*t, z.exp_m1() * 100.0))
                .collect(),
        ),
    };
    resp.notes.insert("curve".into(), name.into());
    resp.notes.insert("curve_date".into(), date.to_string());
    resp.tables.push(
        TableBuilder::new("curve")
            .num("t", rows.iter().map(|r| Some(r.0)).collect())
            .num("rate", rows.iter().map(|r| Some(r.1)).collect())
            .build(),
    );
}
