//! FX boards of the parity batch T: `FRD` (forwards), `FXFM` (probability distribution),
//! `FXFC` (forecasts) and the FX contributors of `ALLQ` (`allqfx`).
//!
//! Inputs, all display references:
//! * **Official spot**: the Fed H.10 noon buying rates (FRED `DEXUSEU`, `DEXJPUS`, …,
//!   BYOK key) and the BCB PTAX sell fixing (SGS 1) for BRL, crossed through USD.
//! * **Live spot** (personal use, off by default): Yahoo `<BASE><QUOTE>=X`.
//! * **Curves** per currency (covered parity on policy / interbank / government rates):
//!   USD = effective fed funds + Treasury constant maturities; EUR = €STR, 3-month
//!   interbank, 10-year government (OECD via FRED); GBP = SONIA + OECD; JPY, CHF, CAD, AUD,
//!   NZD, MXN, CNY = OECD 3-month and 10-year; BRL = CDI (SGS 4389), flat. Monthly OECD
//!   points lag; each point's date is shown.
//! * `FXFC`: BCB Focus annual `Câmbio` survey (USD/BRL) plus reference models (random
//!   walk, 12-month mean, 12-month momentum; labelled "model") and the forward.
//! * `ALLQ` FX: Yahoo (personal use), brapi Pro indicative quotes, BCB PTAX, ECB
//!   reference rates and Fed H.10, with the median composite.
//!
//! The maths is `sentinel_core::fxmath`.

use std::collections::BTreeMap;
use std::sync::Arc;

use jiff::civil::Date;
use jiff::{Timestamp, ToSpan};
use sentinel_core::fxmath::{
    ewma_vol, forward, log_returns, lognormal_range, median, model_forecasts, prob_above,
    prob_between, prob_touch, realized_vol, Curve, FXFM_HORIZONS, FX_TENORS,
};
use sentinel_core::shp1::{BoardReq, BoardResp, TableBuilder, INVALID_ARGUMENT};

use super::{since, today, Series};
use crate::ingest::source::provider_error_code;
use crate::market::board::n::Agg;
use crate::market::board::{day_ms, fmt_num, param, BoardResult, BoardService};
use crate::market::keyed::Snap;

/// Where a series comes from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Src {
    Fred(&'static str),
    Sgs(u32),
}

impl Src {
    fn label(self) -> String {
        match self {
            Self::Fred(id) => format!("FRED {id}"),
            Self::Sgs(code) => format!("SGS {code}"),
        }
    }
}

/// A currency: its official USD rate (`series`, `true` when quoted as units per USD)
/// and its curve points `(calendar days, series)`.
#[derive(Debug, Clone, Copy)]
pub struct Ccy {
    pub code: &'static str,
    pub spot: Option<(Src, bool)>,
    pub curve: &'static [(i64, Src)],
}

use Src::{Fred, Sgs};

/// Currencies served.
pub const CCYS: [Ccy; 11] = [
    Ccy {
        code: "USD",
        spot: None,
        curve: &[
            (1, Fred("DFF")),
            (30, Fred("DGS1MO")),
            (91, Fred("DGS3MO")),
            (182, Fred("DGS6MO")),
            (365, Fred("DGS1")),
            (730, Fred("DGS2")),
            (1_095, Fred("DGS3")),
            (1_826, Fred("DGS5")),
            (2_557, Fred("DGS7")),
            (3_652, Fred("DGS10")),
        ],
    },
    Ccy {
        code: "EUR",
        spot: Some((Fred("DEXUSEU"), false)),
        curve: &[
            (1, Fred("ECBESTRVOLWGTTRMDMNRT")),
            (91, Fred("IR3TIB01EZM156N")),
            (3_652, Fred("IRLTLT01EZM156N")),
        ],
    },
    Ccy {
        code: "GBP",
        spot: Some((Fred("DEXUSUK"), false)),
        curve: &[
            (1, Fred("IUDSOIA")),
            (91, Fred("IR3TIB01GBM156N")),
            (3_652, Fred("IRLTLT01GBM156N")),
        ],
    },
    Ccy {
        code: "JPY",
        spot: Some((Fred("DEXJPUS"), true)),
        curve: &[
            (91, Fred("IR3TIB01JPM156N")),
            (3_652, Fred("IRLTLT01JPM156N")),
        ],
    },
    Ccy {
        code: "CHF",
        spot: Some((Fred("DEXSZUS"), true)),
        curve: &[
            (91, Fred("IR3TIB01CHM156N")),
            (3_652, Fred("IRLTLT01CHM156N")),
        ],
    },
    Ccy {
        code: "CAD",
        spot: Some((Fred("DEXCAUS"), true)),
        curve: &[
            (91, Fred("IR3TIB01CAM156N")),
            (3_652, Fred("IRLTLT01CAM156N")),
        ],
    },
    Ccy {
        code: "AUD",
        spot: Some((Fred("DEXUSAL"), false)),
        curve: &[
            (91, Fred("IR3TIB01AUM156N")),
            (3_652, Fred("IRLTLT01AUM156N")),
        ],
    },
    Ccy {
        code: "NZD",
        spot: Some((Fred("DEXUSNZ"), false)),
        curve: &[
            (91, Fred("IR3TIB01NZM156N")),
            (3_652, Fred("IRLTLT01NZM156N")),
        ],
    },
    Ccy {
        code: "MXN",
        spot: Some((Fred("DEXMXUS"), true)),
        curve: &[
            (91, Fred("IR3TIB01MXM156N")),
            (3_652, Fred("IRLTLT01MXM156N")),
        ],
    },
    Ccy {
        code: "CNY",
        spot: Some((Fred("DEXCHUS"), true)),
        curve: &[(91, Fred("IR3TIB01CNM156N"))],
    },
    Ccy {
        code: "BRL",
        spot: Some((Sgs(1), true)),
        curve: &[(1, Sgs(4_389))],
    },
];

/// The currency entry of a code.
#[must_use]
pub fn ccy(code: &str) -> Option<&'static Ccy> {
    CCYS.iter().find(|c| c.code == code)
}

/// `(base, quote)` of a 6-letter pair key of served currencies.
#[must_use]
pub fn pair_of(key: &str) -> Option<(&'static Ccy, &'static Ccy)> {
    let k = key.trim().to_ascii_uppercase().replace(['/', '-'], "");
    if k.len() != 6 || !k.is_ascii() {
        return None;
    }
    let (b, q) = (ccy(&k[..3])?, ccy(&k[3..])?);
    (b.code != q.code).then_some((b, q))
}

/// USD per unit of a currency from its official series value.
fn usd_per(c: &Ccy, v: f64) -> Option<f64> {
    match c.spot {
        None => Some(1.0),
        Some((_, true)) => (v > 0.0).then(|| 1.0 / v),
        Some((_, false)) => Some(v),
    }
}

/// The pair's official daily history (both legs on the same date).
#[must_use]
pub fn pair_history(base: &Ccy, quote: &Ccy, b: &[(Date, f64)], q: &[(Date, f64)]) -> Series {
    let qmap: BTreeMap<Date, f64> = q.iter().copied().collect();
    let dates: Vec<Date> = match (base.spot.is_none(), quote.spot.is_none()) {
        (true, _) => q.iter().map(|p| p.0).collect(),
        (_, true) => b.iter().map(|p| p.0).collect(),
        _ => b
            .iter()
            .map(|p| p.0)
            .filter(|d| qmap.contains_key(d))
            .collect(),
    };
    let bmap: BTreeMap<Date, f64> = b.iter().copied().collect();
    dates
        .into_iter()
        .filter_map(|d| {
            let bu = if base.spot.is_none() {
                Some(1.0)
            } else {
                usd_per(base, *bmap.get(&d)?)
            }?;
            let qu = if quote.spot.is_none() {
                Some(1.0)
            } else {
                usd_per(quote, *qmap.get(&d)?)
            }?;
            (qu > 0.0).then(|| (d, bu / qu)).filter(|p| p.1.is_finite())
        })
        .collect()
}

/// Everything a pair board reads.
#[derive(Debug, Default)]
pub struct FxInputs {
    pub history: Series,
    /// `(value, source, as-of text)`.
    pub spot: Option<(f64, String, String)>,
    pub personal_use: bool,
    pub base_curve: Curve,
    pub quote_curve: Curve,
    /// `(ccy, days, rate, series, date)`.
    pub curve_rows: Vec<(String, i64, f64, String, Date)>,
}

impl BoardService {
    async fn t_src(self: &Arc<Self>, src: Src, start: Date) -> Snap<Series> {
        match src {
            Src::Fred(id) => self.t_fred_series(id, start, None).await,
            Src::Sgs(code) => self.t_sgs(code, start).await,
        }
    }

    async fn t_srcs(self: &Arc<Self>, srcs: &[Src], start: Date) -> Vec<Snap<Series>> {
        let handles: Vec<_> = srcs
            .iter()
            .map(|s| {
                let (this, s) = (Arc::clone(self), *s);
                tokio::spawn(async move { this.t_src(s, start).await })
            })
            .collect();
        let mut out = Vec::new();
        for h in handles {
            out.push(h.await.unwrap_or(Snap {
                value: None,
                error: Some(sentinel_core::shp1::STORAGE),
                refreshing: false,
            }));
        }
        out
    }

    /// The live Yahoo quote of a pair (personal use), `None` when that source is off.
    async fn t_yahoo_pair(
        self: &Arc<Self>,
        base: &str,
        quote: &str,
    ) -> Option<Snap<Vec<sentinel_providers::personal::yahoo::YahooBatchQuote>>> {
        let yahoo = self.src.yahoo.clone()?;
        let symbol = format!("{base}{quote}=X");
        Some(
            self.t
                .yahoo
                .get(&symbol.clone(), move || async move {
                    yahoo
                        .fetch_quote_batch(&[symbol.as_str()])
                        .await
                        .map_err(|e| provider_error_code(&e))
                })
                .await,
        )
    }

    /// Reads a pair's inputs; `curves` adds both curves, `years` sizes the history.
    #[allow(clippy::too_many_arguments)]
    pub(crate) async fn fx_inputs(
        self: &Arc<Self>,
        base: &'static Ccy,
        quote: &'static Ccy,
        years: i64,
        curves: bool,
        spot_mode: &str,
        as_of: Timestamp,
        agg: &mut Agg,
    ) -> FxInputs {
        let start = since(self, years);
        let spot_srcs: Vec<Src> = [base.spot, quote.spot]
            .iter()
            .flatten()
            .map(|s| s.0)
            .collect();
        let rate_start = today(self).checked_sub(400.days()).unwrap_or(start);
        let curve_srcs: Vec<(String, i64, Src)> = if curves {
            [base, quote]
                .iter()
                .flat_map(|c| c.curve.iter().map(|(d, s)| (c.code.to_owned(), *d, *s)))
                .collect()
        } else {
            Vec::new()
        };
        let rate_list: Vec<Src> = curve_srcs.iter().map(|c| c.2).collect();
        let (spots, rates, yahoo) = tokio::join!(
            self.t_srcs(&spot_srcs, start),
            self.t_srcs(&rate_list, rate_start),
            async {
                if spot_mode == "OFFICIAL" {
                    None
                } else {
                    self.t_yahoo_pair(base.code, quote.code).await
                }
            }
        );
        let mut legs = spots
            .iter()
            .map(|s| agg.add(s, as_of).cloned().unwrap_or_default());
        let b = if base.spot.is_some() {
            legs.next().unwrap_or_default()
        } else {
            Vec::new()
        };
        let q = if quote.spot.is_some() {
            legs.next().unwrap_or_default()
        } else {
            Vec::new()
        };
        let mut out = FxInputs {
            history: pair_history(base, quote, &b, &q),
            ..FxInputs::default()
        };
        if let Some((d, v)) = out.history.last() {
            out.spot = Some((*v, "official".to_owned(), d.to_string()));
        }
        if let Some(snap) = yahoo {
            if let Some(q) = agg.add(&snap, as_of).and_then(|v| v.first()) {
                out.spot = Some((
                    q.price,
                    "yahoo".to_owned(),
                    q.price_time.map_or_else(String::new, |t| t.to_string()),
                ));
                out.personal_use = true;
            }
        }
        let mut bpts = Vec::new();
        let mut qpts = Vec::new();
        for ((c, days, src), snap) in curve_srcs.iter().zip(&rates) {
            let Some(s) = agg.add(snap, as_of) else {
                continue;
            };
            let Some((d, r)) = s.last() else { continue };
            out.curve_rows.push((c.clone(), *days, *r, src.label(), *d));
            if c == base.code {
                bpts.push((*days, *r));
            } else {
                qpts.push((*days, *r));
            }
        }
        out.base_curve = Curve::new(bpts);
        out.quote_curve = Curve::new(qpts);
        out
    }

    fn pair_key(
        req: &BoardReq,
        default: &str,
    ) -> Result<(&'static Ccy, &'static Ccy), (&'static str, &'static str)> {
        let key = if req.key == "*" {
            default
        } else {
            req.key.as_str()
        };
        pair_of(key).ok_or((
            INVALID_ARGUMENT,
            "pair: two of USD EUR GBP JPY CHF CAD AUD NZD MXN CNY BRL",
        ))
    }

    fn spot_mode(req: &BoardReq) -> Result<String, (&'static str, &'static str)> {
        let m = param(req, "spot").unwrap_or_else(|| "AUTO".to_owned());
        if ["AUTO", "OFFICIAL", "LIVE"].contains(&m.as_str()) {
            Ok(m)
        } else {
            Err((INVALID_ARGUMENT, "spot is AUTO, OFFICIAL or LIVE"))
        }
    }

    fn fx_notes(resp: &mut BoardResp, base: &Ccy, quote: &Ccy, inp: &FxInputs) {
        resp.notes
            .insert("pair".into(), format!("{}{}", base.code, quote.code));
        if let Some((v, src, at)) = &inp.spot {
            resp.notes.insert("spot".into(), format!("{v:.6}"));
            resp.notes.insert("spot_source".into(), src.clone());
            resp.notes.insert("spot_at".into(), at.clone());
        }
    }

    /// `FRD`: covered-parity forward points and outrights from ON to 10 years.
    pub(crate) async fn frd_board(
        self: &Arc<Self>,
        req: &BoardReq,
        as_of: Timestamp,
    ) -> BoardResult {
        let (base, quote) = Self::pair_key(req, "EURUSD")?;
        let mode = Self::spot_mode(req)?;
        let mut agg = Agg::default();
        let inp = self
            .fx_inputs(base, quote, 1, true, &mode, as_of, &mut agg)
            .await;
        let mut resp = BoardResp::empty(req, crate::market::board::missing("fred", false));
        resp.refreshing = agg.refreshing;
        resp.source = agg.source(
            if inp.personal_use {
                "yahoo+fred"
            } else {
                "fred+bcb"
            },
            inp.personal_use,
        );
        Self::fx_notes(&mut resp, base, quote, &inp);
        resp.notes
            .insert("method".into(), "covered parity, mid".into());
        resp.tables.push(curve_table(&inp));
        let Some((spot, _, _)) = inp.spot else {
            return Ok(resp);
        };
        if inp.base_curve.is_empty() || inp.quote_curve.is_empty() {
            resp.notes.insert(
                "why".into(),
                "A curve is missing (FRED key, or no rates for a currency).".into(),
            );
            return Ok(resp);
        }
        let t = today(self);
        let pts: Vec<_> = FX_TENORS
            .iter()
            .map(|(label, days)| {
                (
                    *label,
                    forward(
                        spot,
                        base.code,
                        quote.code,
                        &inp.base_curve,
                        &inp.quote_curve,
                        *days,
                    ),
                )
            })
            .collect();
        resp.tables.push(
            TableBuilder::new("forwards")
                .text("tenor", pts.iter().map(|p| Some(p.0.to_owned())).collect())
                .num("days", FX_TENORS.iter().map(|p| Some(p.1 as f64)).collect())
                .text(
                    "settle",
                    FX_TENORS
                        .iter()
                        .map(|p| t.checked_add(p.1.days()).ok().map(|d| d.to_string()))
                        .collect(),
                )
                .num(
                    "base_rate",
                    pts.iter()
                        .map(|p| p.1.as_ref().map(|f| f.base_rate))
                        .collect(),
                )
                .num(
                    "quote_rate",
                    pts.iter()
                        .map(|p| p.1.as_ref().map(|f| f.quote_rate))
                        .collect(),
                )
                .num(
                    "outright",
                    pts.iter()
                        .map(|p| p.1.as_ref().map(|f| f.outright))
                        .collect(),
                )
                .num(
                    "points",
                    pts.iter().map(|p| p.1.as_ref().map(|f| f.points)).collect(),
                )
                .num(
                    "premium_pct",
                    pts.iter()
                        .map(|p| p.1.as_ref().map(|f| f.premium_pct))
                        .collect(),
                )
                .build(),
        );
        // Broken date (days or YYYY-MM-DD) and forward-forward.
        let broken = param(req, "date")
            .and_then(|d| d.parse::<Date>().ok())
            .map(|d| (d - t).get_days() as i64)
            .or_else(|| param(req, "days").and_then(|d| d.parse().ok()))
            .filter(|d| (1..=3_652).contains(d));
        if let Some(days) = broken {
            if let Some(f) = forward(
                spot,
                base.code,
                quote.code,
                &inp.base_curve,
                &inp.quote_curve,
                days,
            ) {
                resp.notes.insert("broken_days".into(), days.to_string());
                resp.notes
                    .insert("broken_outright".into(), format!("{:.6}", f.outright));
                resp.notes
                    .insert("broken_points".into(), format!("{:.2}", f.points));
            }
        }
        // Forward-forward legs: a tenor (`3M`) or calendar days.
        let leg = |name: &str| -> Option<i64> {
            let v = param(req, name)?.to_ascii_uppercase();
            FX_TENORS
                .iter()
                .find(|p| p.0 == v)
                .map(|p| p.1)
                .or_else(|| v.parse().ok())
        };
        let (from, to) = (leg("from"), leg("to"));
        if let (Some(a), Some(b)) = (from, to) {
            let fa = forward(
                spot,
                base.code,
                quote.code,
                &inp.base_curve,
                &inp.quote_curve,
                a,
            );
            let fb = forward(
                spot,
                base.code,
                quote.code,
                &inp.base_curve,
                &inp.quote_curve,
                b,
            );
            if let (Some(fa), Some(fb), true) = (fa, fb, a < b) {
                resp.notes.insert(
                    "fwdfwd_points".into(),
                    format!("{:.2}", fb.points - fa.points),
                );
                resp.notes.insert(
                    "fwdfwd_swap".into(),
                    format!("{:.6}", fb.outright - fa.outright),
                );
            }
        }
        Ok(resp)
    }

    /// `FXFM`: lognormal price ranges by horizon around the forward, and the scenario
    /// calculator.
    pub(crate) async fn fxfm_board(
        self: &Arc<Self>,
        req: &BoardReq,
        as_of: Timestamp,
    ) -> BoardResult {
        let (base, quote) = Self::pair_key(req, "EURUSD")?;
        let mode = Self::spot_mode(req)?;
        let vol_mode = param(req, "vol").unwrap_or_else(|| "HIST".to_owned());
        let typed: Option<f64> = vol_mode
            .parse::<f64>()
            .ok()
            .filter(|v| *v > 0.0 && *v < 200.0);
        if typed.is_none() && !["HIST", "EWMA"].contains(&vol_mode.as_str()) {
            return Err((
                INVALID_ARGUMENT,
                "vol is HIST, EWMA or a number (% per year)",
            ));
        }
        let mut agg = Agg::default();
        let inp = self
            .fx_inputs(base, quote, 2, true, &mode, as_of, &mut agg)
            .await;
        let mut resp = BoardResp::empty(req, crate::market::board::missing("fred", false));
        resp.refreshing = agg.refreshing;
        resp.source = agg.source(
            if inp.personal_use {
                "yahoo+fred"
            } else {
                "fred+bcb"
            },
            inp.personal_use,
        );
        Self::fx_notes(&mut resp, base, quote, &inp);
        let closes: Vec<f64> = inp.history.iter().map(|p| p.1).collect();
        let r = log_returns(&closes);
        let vol = match (typed, vol_mode.as_str()) {
            (Some(v), _) => Some(v / 100.0),
            (None, "EWMA") => ewma_vol(&r, 0.94),
            _ => realized_vol(&r, 63),
        };
        resp.notes.insert(
            "vol_source".into(),
            if typed.is_some() {
                "typed".into()
            } else if vol_mode == "EWMA" {
                "EWMA 0.94 (model)".into()
            } else {
                "realized 63d".into()
            },
        );
        resp.notes
            .insert("vol".into(), fmt_num(vol.map(|v| v * 100.0), 2));
        let vols = super::usd::vol_lines(&inp.history);
        resp.tables.push(
            TableBuilder::new("history")
                .num("date", vols.iter().map(|v| day_ms(v.0)).collect())
                .num("close", vols.iter().map(|v| Some(v.1)).collect())
                .num("vol21", vols.iter().map(|v| v.2).collect())
                .num("vol63", vols.iter().map(|v| v.3).collect())
                .build(),
        );
        let (Some((spot, _, _)), Some(vol)) = (inp.spot, vol) else {
            return Ok(resp);
        };
        let center = |days: i64| {
            forward(
                spot,
                base.code,
                quote.code,
                &inp.base_curve,
                &inp.quote_curve,
                days,
            )
            .map_or(spot, |f| f.outright)
        };
        #[allow(clippy::type_complexity)]
        let mut rows: Vec<(String, i64, f64, [Option<(f64, f64)>; 3], Option<f64>)> = Vec::new();
        let mut horizons: Vec<(String, i64)> = FXFM_HORIZONS
            .iter()
            .map(|(l, d)| ((*l).to_owned(), *d))
            .collect();
        let t = today(self);
        if let Some(d) = param(req, "date").and_then(|d| d.parse::<Date>().ok()) {
            let days = (d - t).get_days() as i64;
            if (1..=3_652).contains(&days) {
                horizons.push((d.to_string(), days));
            }
        }
        for (label, days) in &horizons {
            let tt = *days as f64 / 365.0;
            let c = center(*days);
            let bands =
                [1.0, 2.0, 3.0].map(|k| lognormal_range(c, vol, tt, k).map(|(lo, hi, _)| (lo, hi)));
            rows.push((label.clone(), *days, c, bands, prob_above(c, vol, tt, spot)));
        }
        let band = |k: usize, hi: bool| {
            rows.iter()
                .map(|r| r.3[k].map(|b| if hi { b.1 } else { b.0 }))
                .collect::<Vec<_>>()
        };
        resp.tables.push(
            TableBuilder::new("ranges")
                .text("horizon", rows.iter().map(|r| Some(r.0.clone())).collect())
                .num("days", rows.iter().map(|r| Some(r.1 as f64)).collect())
                .num("forward", rows.iter().map(|r| Some(r.2)).collect())
                .num("lo1", band(0, false))
                .num("hi1", band(0, true))
                .num("lo2", band(1, false))
                .num("hi2", band(1, true))
                .num("lo3", band(2, false))
                .num("hi3", band(2, true))
                .num(
                    "p_above_spot",
                    rows.iter().map(|r| r.4.map(|p| p * 100.0)).collect(),
                )
                .build(),
        );
        // Calculator.
        if let (Some(kind), Some(level)) = (
            param(req, "calc"),
            param(req, "level").and_then(|l| l.parse::<f64>().ok()),
        ) {
            let days = param(req, "horizon")
                .and_then(|h| horizons.iter().find(|x| x.0 == h).map(|x| x.1))
                .unwrap_or(91);
            let tt = days as f64 / 365.0;
            let c = center(days);
            let p = match kind.as_str() {
                "ABOVE" => prob_above(c, vol, tt, level),
                "BELOW" => prob_above(c, vol, tt, level).map(|p| 1.0 - p),
                "BETWEEN" => param(req, "level2")
                    .and_then(|l| l.parse::<f64>().ok())
                    .and_then(|l2| prob_between(c, vol, tt, level.min(l2), level.max(l2))),
                "TOUCH" => prob_touch(spot, vol, tt, level),
                _ => return Err((INVALID_ARGUMENT, "calc is ABOVE, BELOW, BETWEEN or TOUCH")),
            };
            resp.notes
                .insert("calc".into(), format!("{kind} {level} in {days}d"));
            resp.notes
                .insert("calc_prob".into(), fmt_num(p.map(|x| x * 100.0), 1));
        }
        Ok(resp)
    }

    /// `FXFC`: published forecasts (BCB Focus for USD/BRL), reference models and the
    /// forward, by year-end target.
    pub(crate) async fn fxfc_board(
        self: &Arc<Self>,
        req: &BoardReq,
        as_of: Timestamp,
    ) -> BoardResult {
        let (base, quote) = Self::pair_key(req, "USDBRL")?;
        let mut agg = Agg::default();
        let inp = self
            .fx_inputs(base, quote, 5, true, "OFFICIAL", as_of, &mut agg)
            .await;
        let usdbrl = base.code == "USD" && quote.code == "BRL";
        let focus = if usdbrl {
            let src = self.src.t.sgs.clone();
            let since = today(self)
                .checked_sub(400.days())
                .unwrap_or_else(|_| today(self));
            let snap = self
                .t
                .focus
                .get("Câmbio", move || async move {
                    let Some(sgs) = src else {
                        return Err(sentinel_core::shp1::NO_SOURCE);
                    };
                    sgs.focus_annual("Câmbio", since)
                        .await
                        .map_err(|e| provider_error_code(&e))
                })
                .await;
            agg.add(&snap, as_of).cloned()
        } else {
            None
        };
        let mut resp = BoardResp::empty(req, crate::market::board::missing("bcb", false));
        resp.refreshing = agg.refreshing;
        resp.source = agg.source("bcb+fred", false);
        Self::fx_notes(&mut resp, base, quote, &inp);
        // Monthly averages.
        let mut monthly: BTreeMap<Date, (f64, usize)> = BTreeMap::new();
        for (d, v) in &inp.history {
            let e = monthly.entry(d.first_of_month()).or_insert((0.0, 0));
            e.0 += v;
            e.1 += 1;
        }
        let months: Vec<(Date, f64)> = monthly
            .iter()
            .map(|(d, (s, n))| (*d, s / *n as f64))
            .collect();
        resp.tables.push(
            TableBuilder::new("history")
                .num("month", months.iter().map(|m| day_ms(m.0)).collect())
                .num("value", months.iter().map(|m| Some(m.1)).collect())
                .build(),
        );
        let t = today(self);
        let mut target = Vec::new();
        let mut who = Vec::new();
        let mut kind = Vec::new();
        let mut value = Vec::new();
        let mut published = Vec::new();
        let mut extra: Vec<Option<String>> = Vec::new();
        let values: Vec<f64> = months.iter().map(|m| m.1).collect();
        for year in t.year()..=t.year() + 2 {
            let Ok(end) = Date::new(year, 12, 31) else {
                continue;
            };
            let days = (end - t).get_days() as i64;
            let label = format!("{year}-12-31");
            if let Some(rows) = &focus {
                if let Some(last) = rows
                    .iter()
                    .filter(|r| r.reference == year)
                    .max_by_key(|r| r.date)
                {
                    for (name, v) in [
                        ("Focus median", last.median),
                        ("Focus mean", last.mean),
                        ("Focus min", last.min),
                        ("Focus max", last.max),
                    ] {
                        target.push(Some(label.clone()));
                        who.push(Some(name.to_owned()));
                        kind.push(Some("survey".to_owned()));
                        value.push(v);
                        published.push(Some(last.date.to_string()));
                        extra.push(last.respondents.map(|n| format!("{n:.0} respondents")));
                    }
                    if year == t.year() + 1 {
                        resp.notes
                            .insert("focus_next_year".into(), fmt_num(last.median, 4));
                    }
                }
            }
            let (rw, mean, mom) = model_forecasts(&values, days.max(1) as f64 / 30.4);
            for (name, v) in [
                ("Random walk", rw),
                ("12-month mean", mean),
                ("12-month momentum", mom),
            ] {
                target.push(Some(label.clone()));
                who.push(Some(name.to_owned()));
                kind.push(Some("model".to_owned()));
                value.push(v);
                published.push(months.last().map(|m| m.0.to_string()));
                extra.push(None);
            }
            if let Some((spot, _, _)) = inp.spot {
                let f = (days > 0)
                    .then(|| {
                        forward(
                            spot,
                            base.code,
                            quote.code,
                            &inp.base_curve,
                            &inp.quote_curve,
                            days,
                        )
                    })
                    .flatten();
                target.push(Some(label.clone()));
                who.push(Some("Forward (covered parity)".to_owned()));
                kind.push(Some("forward".to_owned()));
                value.push(f.map(|f| f.outright));
                published.push(Some(t.to_string()));
                extra.push(Some("reference only".to_owned()));
            }
        }
        let survey: Vec<f64> = who
            .iter()
            .zip(&value)
            .zip(&target)
            .filter(|((w, _), tg)| {
                w.as_deref() == Some("Focus median")
                    && tg.as_deref() == Some(&format!("{}-12-31", t.year()))
            })
            .filter_map(|((_, v), _)| *v)
            .collect();
        resp.notes
            .insert("focus_this_year".into(), fmt_num(median(&survey), 4));
        if !usdbrl {
            resp.notes.insert(
                "surveys".into(),
                "Published surveys: USD/BRL (BCB Focus) only".into(),
            );
        }
        resp.tables.push(
            TableBuilder::new("forecasts")
                .text("target", target)
                .text("contributor", who)
                .text("kind", kind)
                .num("value", value)
                .text("published", published)
                .text("note", extra)
                .build(),
        );
        if let Some(rows) = &focus {
            let rows: Vec<_> = rows.iter().filter(|r| r.reference >= t.year()).collect();
            resp.tables.push(
                TableBuilder::new("survey_history")
                    .num("date", rows.iter().map(|r| day_ms(r.date)).collect())
                    .num(
                        "reference",
                        rows.iter().map(|r| Some(f64::from(r.reference))).collect(),
                    )
                    .num("median", rows.iter().map(|r| r.median).collect())
                    .num("min", rows.iter().map(|r| r.min).collect())
                    .num("max", rows.iter().map(|r| r.max).collect())
                    .build(),
            );
        }
        Ok(resp)
    }

    /// `ALLQ` FX: every contributor of a pair with the median composite.
    pub(crate) async fn allqfx_board(
        self: &Arc<Self>,
        req: &BoardReq,
        as_of: Timestamp,
    ) -> BoardResult {
        let (base, quote) = Self::pair_key(req, "EURUSD")?;
        let mut agg = Agg::default();
        // Official legs and the live quote.
        let inp = self
            .fx_inputs(base, quote, 1, false, "AUTO", as_of, &mut agg)
            .await;
        let ecb_src = self.src.t.ecb.clone();
        let ecb_snap = self
            .t
            .ecb
            .get("daily", move || async move {
                let Some(ecb) = ecb_src else {
                    return Err(sentinel_core::shp1::NO_SOURCE);
                };
                ecb.daily().await.map_err(|e| provider_error_code(&e))
            })
            .await;
        let ecb = agg.add(&ecb_snap, as_of).cloned();
        let brapi = match self.brapi_key().await {
            Ok((gateway, token)) => {
                let api = sentinel_providers::brapi::v2::BrapiV2::new(
                    gateway,
                    token,
                    &self.brapi_api_root(),
                );
                let id = format!("{}-{}", base.code, quote.code);
                let snap = self
                    .t
                    .mfx_quotes
                    .get(&format!("cur:{id}"), move || async move {
                        sentinel_providers::brapi::mfx::currency(&api, &[id])
                            .await
                            .map_err(|e| provider_error_code(&e))
                    })
                    .await;
                agg.add(&snap, as_of).and_then(|v| v.first().cloned())
            }
            Err(_) => None,
        };
        let mut resp = BoardResp::empty(req, crate::market::board::missing("fred", false));
        resp.refreshing = agg.refreshing;
        resp.source = agg.source(
            if inp.personal_use {
                "yahoo+official"
            } else {
                "official"
            },
            inp.personal_use,
        );
        resp.notes
            .insert("pair".into(), format!("{}{}", base.code, quote.code));

        // (source, kind, bid, ask, mid, time)
        #[allow(clippy::type_complexity)]
        let mut rows: Vec<(String, &str, Option<f64>, Option<f64>, f64, String)> = Vec::new();
        if let (Some((v, src, at)), true) = (&inp.spot, inp.personal_use) {
            rows.push((
                format!("{src} (personal use)"),
                "market",
                None,
                None,
                *v,
                at.clone(),
            ));
        }
        if let Some(q) = &brapi {
            if let Some(mid) = q.price {
                rows.push((
                    "brapi (indicative)".into(),
                    "market",
                    q.bid,
                    q.ask,
                    mid,
                    q.at.map_or_else(String::new, |t| t.to_string()),
                ));
            }
        }
        if let Some(r) = &ecb {
            if let Some(x) = r.cross(base.code, quote.code) {
                rows.push((
                    "ECB reference".into(),
                    "fixing",
                    None,
                    None,
                    x,
                    r.date.to_string(),
                ));
            }
        }
        if let Some((d, v)) = inp.history.last() {
            let name = if base.code == "BRL" || quote.code == "BRL" {
                "PTAX / Fed H.10"
            } else {
                "Fed H.10 (noon NY)"
            };
            rows.push((name.into(), "fixing", None, None, *v, d.to_string()));
        }
        let market: Vec<f64> = rows
            .iter()
            .filter(|r| r.1 == "market")
            .map(|r| r.4)
            .collect();
        let all: Vec<f64> = rows.iter().map(|r| r.4).collect();
        let composite = median(if market.is_empty() { &all } else { &market });
        resp.notes.insert(
            "composite".into(),
            composite.map_or_else(|| "—".into(), |c| format!("{c:.6}")),
        );
        let pip = sentinel_core::fxmath::pip_factor(quote.code);
        resp.tables.push(
            TableBuilder::new("contributors")
                .text("source", rows.iter().map(|r| Some(r.0.clone())).collect())
                .text("kind", rows.iter().map(|r| Some(r.1.to_owned())).collect())
                .num("bid", rows.iter().map(|r| r.2).collect())
                .num("ask", rows.iter().map(|r| r.3).collect())
                .num("mid", rows.iter().map(|r| Some(r.4)).collect())
                .num(
                    "spread_pips",
                    rows.iter()
                        .map(|r| match (r.2, r.3) {
                            (Some(b), Some(a)) => Some((a - b) * pip),
                            _ => None,
                        })
                        .collect(),
                )
                .num(
                    "dev_bps",
                    rows.iter()
                        .map(|r| composite.map(|c| (r.4 / c - 1.0) * 10_000.0))
                        .collect(),
                )
                .text("time", rows.iter().map(|r| Some(r.5.clone())).collect())
                .build(),
        );
        Ok(resp)
    }
}

impl BoardService {
    /// The brapi API root (`…/api`), from the derivatives override when one is set.
    pub(crate) fn brapi_api_root(&self) -> String {
        self.src
            .brapi_base
            .as_deref()
            .map_or(sentinel_providers::brapi::v2::BRAPI_API, |b| {
                b.trim_end_matches('/').trim_end_matches("/v2")
            })
            .to_owned()
    }
}

fn curve_table(inp: &FxInputs) -> sentinel_core::shp1::BoardTableDto {
    TableBuilder::new("curves")
        .text(
            "ccy",
            inp.curve_rows.iter().map(|r| Some(r.0.clone())).collect(),
        )
        .num(
            "days",
            inp.curve_rows.iter().map(|r| Some(r.1 as f64)).collect(),
        )
        .num("rate", inp.curve_rows.iter().map(|r| Some(r.2)).collect())
        .text(
            "series",
            inp.curve_rows.iter().map(|r| Some(r.3.clone())).collect(),
        )
        .text(
            "date",
            inp.curve_rows
                .iter()
                .map(|r| Some(r.4.to_string()))
                .collect(),
        )
        .build()
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::float_cmp)]
    use super::*;

    #[test]
    fn pairs_and_history_cross_through_usd() {
        assert!(pair_of("EUR/USD").is_some());
        assert!(pair_of("EURXXX").is_none());
        assert!(pair_of("USDUSD").is_none());
        let (eur, brl) = pair_of("EURBRL").unwrap();
        let d = Date::constant(2026, 12, 9);
        // EURUSD 1.10 (USD per EUR), USDBRL 5.0 (BRL per USD) → EURBRL 5.5.
        let h = pair_history(eur, brl, &[(d, 1.1)], &[(d, 5.0)]);
        assert!((h[0].1 - 5.5).abs() < 1e-12);
        let (usd, jpy) = pair_of("USDJPY").unwrap();
        let h = pair_history(usd, jpy, &[], &[(d, 150.0)]);
        assert!((h[0].1 - 150.0).abs() < 1e-9);
    }
}
