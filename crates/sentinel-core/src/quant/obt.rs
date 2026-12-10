//! `OBT`: monthly-rolled back-test of simple option strategies on a stock, model-priced
//! (PersonalBB `optbacktest.py`, model mode): European Black–Scholes (no dividends) with
//! one volatility per roll (trailing realised volatility × multiplier + add-on, floored at
//! 5 %), monthly third-Friday expiries at least 5 weekdays away, settlement at intrinsic
//! value and an immediate re-open at the same close. The cash leg earns a constant rate.
//!
//! Strategies: `CC` covered call (stock + short call), `PP` protective put (stock + long
//! put), `SP` cash-secured short put, `STRADDLE` long call + put.

use arrow_array::RecordBatch;
use arrow_schema::ArrowError;
use jiff::civil::{Date, Weekday};
use jiff::ToSpan;

use crate::charts::{dates, normal_cdf, nums, table};
use crate::quant::math::{normal_quantile, sd};
use crate::quant::{ints, strs};

/// A strategy.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Strategy {
    CoveredCall,
    ProtectivePut,
    ShortPut,
    Straddle,
}

impl Strategy {
    /// Parses `CC`, `PP`, `SP` or `STRADDLE`.
    #[must_use]
    pub fn parse(s: &str) -> Option<Self> {
        Some(match s.to_ascii_uppercase().as_str() {
            "CC" => Self::CoveredCall,
            "PP" => Self::ProtectivePut,
            "SP" => Self::ShortPut,
            "STRADDLE" => Self::Straddle,
            _ => return None,
        })
    }
    /// Code.
    #[must_use]
    pub fn code(self) -> &'static str {
        match self {
            Self::CoveredCall => "CC",
            Self::ProtectivePut => "PP",
            Self::ShortPut => "SP",
            Self::Straddle => "STRADDLE",
        }
    }
}

/// Back-test parameters.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ObtParams {
    pub strategy: Strategy,
    /// Out-of-the-money distance (0.05 = 5 %).
    pub otm: f64,
    /// |Δ| target instead of `otm`.
    pub delta: Option<f64>,
    /// Realised-volatility window (sessions).
    pub window: usize,
    pub vol_mult: f64,
    /// Volatility add-on (0.02 = +2 points).
    pub vol_add: f64,
    /// Cost per trade as a fraction of notional.
    pub cost: f64,
    /// Annual effective cash rate.
    pub rate: f64,
}

/// Black–Scholes price (`call` or put), no dividends.
#[must_use]
pub fn bs_price(call: bool, s: f64, k: f64, t: f64, r: f64, sigma: f64) -> f64 {
    if t <= 0.0 || sigma <= 0.0 {
        return if call {
            (s - k).max(0.0)
        } else {
            (k - s).max(0.0)
        };
    }
    let v = sigma * t.sqrt();
    let d1 = ((s / k).ln() + (r + 0.5 * sigma * sigma) * t) / v;
    let d2 = d1 - v;
    let df = (-r * t).exp();
    if call {
        s * normal_cdf(d1) - k * df * normal_cdf(d2)
    } else {
        k * df * normal_cdf(-d2) - s * normal_cdf(-d1)
    }
}

/// The strike whose |Δ| equals `target`.
#[must_use]
pub fn strike_for_delta(call: bool, s: f64, t: f64, r: f64, sigma: f64, target: f64) -> f64 {
    let nd = if call { target } else { 1.0 - target };
    let d1 = normal_quantile(nd.clamp(1e-6, 1.0 - 1e-6));
    s * (-(d1 * sigma * t.sqrt() - (r + 0.5 * sigma * sigma) * t)).exp()
}

fn third_friday(y: i16, m: i8) -> Option<Date> {
    let first = Date::new(y, m, 1).ok()?;
    let off = (5 - i32::from(first.weekday().to_monday_one_offset())).rem_euclid(7);
    first.checked_add((off + 14).days()).ok()
}

fn weekdays_between(a: Date, b: Date) -> usize {
    let mut n = 0;
    let mut d = a;
    while d < b {
        d = match d.checked_add(1.day()) {
            Ok(x) => x,
            Err(_) => break,
        };
        if !matches!(d.weekday(), Weekday::Saturday | Weekday::Sunday) {
            n += 1;
        }
    }
    n
}

/// The next monthly expiry at least 5 weekdays after `d`.
#[must_use]
pub fn next_expiry(d: Date) -> Option<Date> {
    let (mut y, mut m) = (d.year(), d.month());
    for _ in 0..3 {
        let e = third_friday(y, m)?;
        if e > d && weekdays_between(d, e) >= 5 {
            return Some(e);
        }
        if m == 12 {
            y += 1;
            m = 1;
        } else {
            m += 1;
        }
    }
    None
}

/// One roll.
#[derive(Debug, Clone, PartialEq)]
pub struct Roll {
    pub start: Date,
    pub expiry: Date,
    /// Weekdays to expiry at the roll.
    pub du: usize,
    pub spot: f64,
    pub strike: f64,
    pub sigma: f64,
    pub premium: f64,
    /// Premium as a share of NAV (paid or received).
    pub prem_pct: f64,
    pub nav_start: f64,
    pub nav_end: f64,
    pub spot_end: f64,
    pub ret: f64,
    pub und_ret: f64,
    pub itm: bool,
    pub open: bool,
}

/// One day of the back-test (all rebased to 100).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct NavRow {
    pub date: Date,
    pub nav: f64,
    pub hold: f64,
    pub cash: f64,
}

/// Performance of a daily path.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct ObtStats {
    pub total: Option<f64>,
    pub cagr: Option<f64>,
    pub vol: Option<f64>,
    pub max_dd: Option<f64>,
    pub sharpe: Option<f64>,
}

/// The `OBT` answer.
#[derive(Debug, Clone, PartialEq)]
pub struct Obt {
    pub rows: Vec<NavRow>,
    pub rolls: Vec<Roll>,
    pub strategy: ObtStats,
    pub hold: ObtStats,
    pub cash: ObtStats,
    pub itm_share: Option<f64>,
    pub win_share: Option<f64>,
    pub avg_prem_pct: Option<f64>,
    pub avg_roll: Option<f64>,
    pub best_roll: Option<f64>,
    pub worst_roll: Option<f64>,
    pub avg_sigma: Option<f64>,
    pub costs: f64,
}

#[derive(Debug, Clone, Copy)]
struct Leg {
    call: bool,
    k: f64,
    qty: f64,
}

fn stats(path: &[(Date, f64)], cash_cagr: Option<f64>) -> ObtStats {
    let (Some(f), Some(l)) = (path.first(), path.last()) else {
        return ObtStats::default();
    };
    let rets: Vec<f64> = path.windows(2).map(|w| w[1].1 / w[0].1 - 1.0).collect();
    let yrs =
        l.0.since(f.0)
            .map_or(0.0, |s| f64::from(s.get_days()) / 365.25);
    let total = l.1 / f.1 - 1.0;
    let cagr = (yrs > 0.0 && total > -1.0).then(|| (1.0 + total).powf(1.0 / yrs) - 1.0);
    let vol = sd(&rets).map(|s| s * 252f64.sqrt());
    let mut peak = f64::MIN;
    let mut dd: f64 = 0.0;
    for p in path {
        peak = peak.max(p.1);
        dd = dd.min(p.1 / peak - 1.0);
    }
    ObtStats {
        total: Some(total),
        cagr,
        vol,
        max_dd: Some(dd),
        sharpe: match (cagr, cash_cagr, vol) {
            (Some(c), Some(r), Some(v)) if v > 0.0 => Some((c - r) / v),
            _ => None,
        },
    }
}

/// Runs the back-test over split-neutral closes (at least 40 bars after the window).
#[must_use]
pub fn backtest(closes: &[(Date, f64)], p: &ObtParams) -> Option<Obt> {
    let n = closes.len();
    let start = p.window.max(1);
    if n < start + 40 {
        return None;
    }
    let rc = (1.0 + p.rate).ln();
    let logr: Vec<f64> = closes.windows(2).map(|w| (w[1].1 / w[0].1).ln()).collect();
    let sigma_at = |i: usize| -> f64 {
        let lo = i.saturating_sub(p.window);
        let win = &logr[lo..i];
        let hv = if win.len() >= (p.window / 2).max(2) {
            sd(win).map(|s| s * 252f64.sqrt())
        } else {
            None
        };
        (hv.unwrap_or(0.05) * p.vol_mult + p.vol_add).max(0.05)
    };
    let s0 = closes[start].1;
    let mut nav;
    let mut cash = 0.0;
    let mut shares = 0.0;
    let mut legs: Vec<Leg> = Vec::new();
    let mut costs = 0.0;
    let mut rows = Vec::new();
    let mut rolls: Vec<Roll> = Vec::new();
    let mut expiry: Option<Date> = None;
    let mut sigma = 0.05;
    let mut cash_lvl = 1.0;
    for i in start..n {
        let (d, s) = closes[i];
        if i > start {
            let gap = weekdays_between(closes[i - 1].0, d).max(1) as f64;
            let g = (rc * gap / 252.0).exp();
            cash *= g;
            cash_lvl *= g;
        }
        let tte = |e: Date| weekdays_between(d, e) as f64 / 252.0;
        // Settlement at (or after) expiry.
        let expired = expiry.is_some_and(|e| d >= e || closes.get(i + 1).is_none_or(|x| x.0 > e));
        let mut settled = false;
        if expired && !legs.is_empty() {
            let mut itm = false;
            for l in &legs {
                let iv = if l.call {
                    (s - l.k).max(0.0)
                } else {
                    (l.k - s).max(0.0)
                };
                itm |= iv > 0.0;
                cash += l.qty * iv;
            }
            legs.clear();
            nav = shares * s + cash;
            if let Some(r) = rolls.last_mut() {
                r.nav_end = nav;
                r.spot_end = s;
                r.ret = nav / r.nav_start - 1.0;
                r.und_ret = s / r.spot - 1.0;
                r.itm = itm;
                r.open = false;
            }
            settled = true;
        }
        if (i == start || settled) && i + 1 < n {
            let Some(e) = next_expiry(d) else { break };
            sigma = sigma_at(i);
            let t = tte(e);
            let call_k = |otm: f64| match p.delta {
                Some(dl) => strike_for_delta(true, s, t, rc, sigma, dl),
                None => s * (1.0 + otm),
            };
            let put_k = |otm: f64| match p.delta {
                Some(dl) => strike_for_delta(false, s, t, rc, sigma, dl),
                None => s * (1.0 - otm),
            };
            nav = shares * s + cash;
            if i == start {
                nav = s0;
            }
            let old_shares = shares;
            let (new_shares, new_legs) = match p.strategy {
                Strategy::CoveredCall => {
                    let q = nav / s;
                    (
                        q,
                        vec![Leg {
                            call: true,
                            k: call_k(p.otm),
                            qty: -q,
                        }],
                    )
                }
                Strategy::ProtectivePut => {
                    let k = put_k(p.otm);
                    let q = nav / (s + bs_price(false, s, k, t, rc, sigma));
                    (
                        q,
                        vec![Leg {
                            call: false,
                            k,
                            qty: q,
                        }],
                    )
                }
                Strategy::ShortPut => {
                    let k = put_k(p.otm);
                    (
                        0.0,
                        vec![Leg {
                            call: false,
                            k,
                            qty: -nav / k,
                        }],
                    )
                }
                Strategy::Straddle => {
                    let otm = if p.delta.is_some() { 0.0 } else { p.otm };
                    let k = match p.delta {
                        Some(_) => strike_for_delta(true, s, t, rc, sigma, 0.5),
                        None => s * (1.0 + otm),
                    };
                    let q = nav / s;
                    (
                        0.0,
                        vec![
                            Leg {
                                call: true,
                                k,
                                qty: q,
                            },
                            Leg {
                                call: false,
                                k,
                                qty: q,
                            },
                        ],
                    )
                }
            };
            let premium: f64 = new_legs
                .iter()
                .map(|l| l.qty * bs_price(l.call, s, l.k, t, rc, sigma))
                .sum();
            let fee = new_legs
                .iter()
                .map(|l| l.qty.abs() * s * p.cost)
                .sum::<f64>()
                + (new_shares - old_shares).abs() * s * p.cost;
            costs += fee;
            cash = nav - new_shares * s - premium - fee;
            shares = new_shares;
            legs = new_legs;
            expiry = Some(e);
            rolls.push(Roll {
                start: d,
                expiry: e,
                du: weekdays_between(d, e),
                spot: s,
                strike: legs[0].k,
                sigma,
                premium: premium.abs(),
                prem_pct: premium.abs() / nav,
                nav_start: nav,
                nav_end: nav,
                spot_end: s,
                ret: 0.0,
                und_ret: 0.0,
                itm: false,
                open: true,
            });
        }
        let t = expiry.map_or(0.0, tte);
        let opt: f64 = legs
            .iter()
            .map(|l| l.qty * bs_price(l.call, s, l.k, t, rc, sigma))
            .sum();
        nav = shares * s + cash + opt;
        rows.push(NavRow {
            date: d,
            nav: 100.0 * nav / s0,
            hold: 100.0 * s / s0,
            cash: 100.0 * cash_lvl,
        });
    }
    if let (Some(r), Some(last)) = (rolls.last_mut(), rows.last()) {
        if r.open {
            r.nav_end = last.nav * s0 / 100.0;
            r.spot_end = closes[n - 1].1;
            r.ret = r.nav_end / r.nav_start - 1.0;
            r.und_ret = r.spot_end / r.spot - 1.0;
        }
    }
    let path = |f: fn(&NavRow) -> f64| rows.iter().map(|r| (r.date, f(r))).collect::<Vec<_>>();
    let cash_st = stats(&path(|r| r.cash), None);
    let closed: Vec<&Roll> = rolls.iter().filter(|r| !r.open).collect();
    let m = |xs: Vec<f64>| crate::quant::math::mean(&xs);
    Some(Obt {
        strategy: stats(&path(|r| r.nav), cash_st.cagr),
        hold: stats(&path(|r| r.hold), cash_st.cagr),
        itm_share: (!closed.is_empty())
            .then(|| closed.iter().filter(|r| r.itm).count() as f64 / closed.len() as f64),
        win_share: (!closed.is_empty())
            .then(|| closed.iter().filter(|r| r.ret > 0.0).count() as f64 / closed.len() as f64),
        avg_prem_pct: m(rolls.iter().map(|r| r.prem_pct).collect()),
        avg_roll: m(closed.iter().map(|r| r.ret).collect()),
        best_roll: closed.iter().map(|r| r.ret).reduce(f64::max),
        worst_roll: closed.iter().map(|r| r.ret).reduce(f64::min),
        avg_sigma: m(rolls.iter().map(|r| r.sigma).collect()),
        cash: cash_st,
        costs: costs / s0,
        rows,
        rolls,
    })
}

/// `obt.nav`: `date`, `nav`, `hold`, `cash` (rebased to 100).
///
/// # Errors
/// [`ArrowError`] on a schema mismatch (a bug).
pub fn nav_batch(o: &Obt) -> Result<RecordBatch, ArrowError> {
    let r = &o.rows;
    table(vec![
        ("date", dates(r, |x| x.date)),
        ("nav", nums(r, |x| Some(x.nav))),
        ("hold", nums(r, |x| Some(x.hold))),
        ("cash", nums(r, |x| Some(x.cash))),
    ])
}

/// `obt.rolls` (newest first).
///
/// # Errors
/// [`ArrowError`] on a schema mismatch (a bug).
pub fn rolls_batch(o: &Obt) -> Result<RecordBatch, ArrowError> {
    let r: Vec<&Roll> = o.rolls.iter().rev().collect();
    table(vec![
        ("start", dates(&r, |x| x.start)),
        ("expiry", dates(&r, |x| x.expiry)),
        ("du", ints(&r, |x| Some(x.du as i64))),
        ("spot", nums(&r, |x| Some(x.spot))),
        ("strike", nums(&r, |x| Some(x.strike))),
        ("sigma", nums(&r, |x| Some(x.sigma))),
        ("prem_pct", nums(&r, |x| Some(x.prem_pct))),
        ("spot_end", nums(&r, |x| Some(x.spot_end))),
        ("und_ret", nums(&r, |x| Some(x.und_ret))),
        ("ret", nums(&r, |x| Some(x.ret))),
        ("itm", ints(&r, |x| Some(i64::from(x.itm)))),
        (
            "state",
            strs(&r, |x| {
                Some(if x.open { "open" } else { "closed" }.to_owned())
            }),
        ),
    ])
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;
    use crate::quant::test_noise::noise;

    fn closes(drift: f64) -> Vec<(Date, f64)> {
        let z = noise(1_400, 21);
        let mut d = Date::constant(2020, 1, 1);
        let mut c = 50.0;
        let mut out = Vec::new();
        for e in z {
            if !matches!(d.weekday(), Weekday::Saturday | Weekday::Sunday) {
                c *= (drift + 0.015 * e).exp();
                out.push((d, c));
            }
            d = d.checked_add(1.day()).unwrap();
        }
        out
    }

    fn params(s: Strategy) -> ObtParams {
        ObtParams {
            strategy: s,
            otm: 0.05,
            delta: None,
            window: 21,
            vol_mult: 1.0,
            vol_add: 0.0,
            cost: 0.0,
            rate: 0.0,
        }
    }

    #[test]
    fn put_call_parity_and_delta_strikes() {
        let (s, k, t, r, v) = (100.0, 105.0, 0.25, 0.05, 0.3);
        let c = bs_price(true, s, k, t, r, v);
        let p = bs_price(false, s, k, t, r, v);
        assert!((c - p - (s - k * (-r * t).exp())).abs() < 1e-9);
        let kc = strike_for_delta(true, s, t, r, v, 0.25);
        assert!(kc > s);
        assert_eq!(third_friday(2026, 3), Some(Date::constant(2026, 3, 20)));
        assert_eq!(
            next_expiry(Date::constant(2026, 3, 17)),
            Some(Date::constant(2026, 4, 17))
        );
    }

    #[test]
    fn covered_call_caps_a_rally_and_a_straddle_is_long_vol() {
        let up = closes(0.002);
        let cc = backtest(&up, &params(Strategy::CoveredCall)).unwrap();
        assert!(cc.rolls.len() > 40);
        assert!(cc.strategy.total.unwrap() < cc.hold.total.unwrap());
        assert!(cc.itm_share.unwrap() > 0.2);
        assert_eq!(cc.rows.len(), up.len() - 21);
        let flat = closes(0.0);
        let pp = backtest(&flat, &params(Strategy::ProtectivePut)).unwrap();
        assert!(pp.strategy.max_dd.unwrap() >= pp.hold.max_dd.unwrap() - 1e-9);
        let sp = backtest(&flat, &params(Strategy::ShortPut)).unwrap();
        assert!(sp.avg_prem_pct.unwrap() > 0.0);
        let st = backtest(
            &flat,
            &ObtParams {
                otm: 0.0,
                ..params(Strategy::Straddle)
            },
        )
        .unwrap();
        assert!(st.rolls.iter().all(|r| (r.strike - r.spot).abs() < 1e-9));
        assert_eq!(nav_batch(&st).unwrap().num_rows(), st.rows.len());
        assert!(backtest(&up[..50], &params(Strategy::CoveredCall)).is_none());
    }
}
