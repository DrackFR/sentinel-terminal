//! `CDSW` (PersonalBB `qlcds.py`): a single-name / sovereign CDS on the ISDA standard
//! conventions — fixed running coupon, quarterly IMM accrual (20 Mar/Jun/Sep/Dec,
//! weekends-only Following), CDS2015 semiannual maturity roll, Act/360 premium with the
//! last period including the maturity day, accrued paid on default, step-in T+1 — with
//! a flat hazard rate calibrated to the conventional (quoted) spread. The protection leg
//! is integrated exactly on weekly steps for a piecewise-flat forward rate; accrual on
//! default uses the mid-period approximation.
//!
//! All PVs are in the protection buyer's view; `side = sell` flips the signs.

use jiff::civil::Date;
use jiff::ToSpan;

use super::curve::ZeroCurve;
use super::{act360, act365, add_months, following, solve_increasing, PricingError};

/// Conventional recovery: 40 % senior / sovereign.
pub const RECOVERY_DEFAULT: f64 = 0.40;

/// One CDS trade.
#[derive(Debug, Clone, PartialEq)]
pub struct CdsTrade {
    pub trade: Date,
    pub tenor_years: i32,
    /// Running coupon, bp (100 or 500 by convention).
    pub coupon_bp: f64,
    pub recovery: f64,
    pub notional: f64,
    /// `true` = buy protection.
    pub buy: bool,
}

/// Quoted spread (bp) or upfront (% of notional).
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum CdsQuote {
    SpreadBp(f64),
    UpfrontPct(f64),
}

/// One year of the survival table.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CdsYear {
    pub year: i32,
    pub date: Date,
    pub survival: f64,
    pub default_cum: f64,
    pub default_marginal: f64,
    pub df: f64,
}

/// A priced CDS.
#[derive(Debug, Clone, PartialEq)]
pub struct CdsPrice {
    pub maturity: Date,
    pub accrual_start: Date,
    pub step_in: Date,
    pub cash_settle: Date,
    pub quoted_spread_bp: f64,
    pub par_spread_bp: f64,
    /// Upfront, % of notional (buyer pays when positive).
    pub upfront_pct: f64,
    pub upfront_amount: f64,
    pub clean_price: f64,
    pub accrued_days: i32,
    pub accrued_amount: f64,
    pub cash_settlement: f64,
    pub hazard_rate: f64,
    pub credit_triangle: f64,
    /// Premium leg value of 1 bp running, currency.
    pub rpv01: f64,
    pub cs01: f64,
    pub ir01: f64,
    pub jump_to_default: f64,
    pub default_prob_maturity: f64,
    pub years: Vec<CdsYear>,
}

/// The latest quarterly IMM date (20 Mar/Jun/Sep/Dec) on or before `d`.
#[must_use]
pub fn imm_on_or_before(d: Date) -> Date {
    let (y, m) = (d.year(), d.month());
    let q = ((m - 1) / 3) * 3 + 3; // the quarter's IMM month
    let cand = Date::new(y, q, 20).unwrap_or(d);
    if cand <= d {
        return cand;
    }
    let prev = if q == 3 { (y - 1, 12) } else { (y, q - 3) };
    Date::new(prev.0, prev.1, 20).unwrap_or(d)
}

/// CDS2015 maturity of a `years` contract traded on `trade` (semiannual roll on 20 Mar
/// and 20 Sep to 20 Jun / 20 Dec).
#[must_use]
pub fn cds_maturity(trade: Date, years: i32) -> Option<Date> {
    let md = (trade.month(), trade.day());
    let y = i32::from(trade.year());
    let (yy, m) = if md < (3, 20) {
        (y - 1 + years, 12)
    } else if md < (9, 20) {
        (y + years, 6)
    } else {
        (y + years, 12)
    };
    Date::new(i16::try_from(yy).ok()?, m, 20).ok()
}

/// Accrual periods `(start, end, payment)`: IMM dates adjusted Following; the last end
/// is the maturity plus one day (the maturity day accrues).
fn schedule(trade: Date, maturity: Date) -> Vec<(Date, Date, Date)> {
    let start = imm_on_or_before(trade);
    let mut dates = vec![start];
    let mut k = 1;
    while let Some(d) = add_months(start, 3 * k) {
        if d >= maturity {
            break;
        }
        dates.push(d);
        k += 1;
        if k > 200 {
            break;
        }
    }
    dates.push(maturity);
    let mut out = Vec::new();
    for (i, w) in dates.windows(2).enumerate() {
        let a = if i == 0 { w[0] } else { following(w[0]) };
        let last = i + 2 == dates.len();
        let (end, pay) = if last {
            (w[1].checked_add(1.days()).unwrap_or(w[1]), following(w[1]))
        } else {
            (following(w[1]), following(w[1]))
        };
        out.push((a, end, pay));
    }
    out
}

/// The model's legs for a flat hazard `lambda`, as fractions of notional.
struct Legs {
    /// Protection leg PV (includes `1 − R`).
    prot: f64,
    /// Clean risky annuity (premium per unit running coupon, accrued removed).
    annuity: f64,
}

struct Model<'a> {
    trade: Date,
    step_in: Date,
    maturity: Date,
    sched: Vec<(Date, Date, Date)>,
    recovery: f64,
    curve: &'a ZeroCurve,
    /// Accrued fraction at step-in (Act/360 from the accrual start).
    accrued: f64,
}

impl Model<'_> {
    fn t(&self, d: Date) -> f64 {
        act365(self.trade, d)
    }

    fn legs(&self, lambda: f64, curve: &ZeroCurve) -> Legs {
        let q = |t: f64| (-lambda * t).exp();
        let ts = self.t(self.step_in);
        let mut dirty = 0.0;
        for (a, b, p) in &self.sched {
            let tau = act360(*a, *b);
            let (ta, tb) = (self.t(*a).max(ts), self.t(*b));
            dirty += tau * curve.df(self.t(*p)) * q(tb);
            if tb > ta {
                let mid = (ta + tb) / 2.0;
                let tau_mid = (mid - self.t(*a)) * 365.0 / 360.0;
                dirty += tau_mid * curve.df(mid) * (q(ta) - q(tb));
            }
        }
        // Protection from step-in to the end of the maturity day, weekly steps.
        let end = self.t(self.maturity.checked_add(1.days()).unwrap_or(self.maturity));
        let mut prot = 0.0;
        let mut u0 = ts;
        let step = 7.0 / 365.0;
        while u0 < end - 1e-12 {
            let u1 = (u0 + step).min(end);
            let (d0, d1) = (curve.df(u0), curve.df(u1));
            let dt = u1 - u0;
            let f = if d1 > 0.0 { (d0 / d1).ln() / dt } else { 0.0 };
            let k = lambda + f;
            let integral = if k.abs() < 1e-12 {
                lambda * dt
            } else {
                lambda / k * (1.0 - (-k * dt).exp())
            };
            prot += d0 * q(u0) * integral;
            u0 = u1;
        }
        Legs {
            prot: (1.0 - self.recovery) * prot,
            annuity: dirty - self.accrued,
        }
    }

    /// Flat hazard of a conventional spread.
    fn hazard(&self, spread: f64) -> Result<f64, PricingError> {
        solve_increasing(1e-10, 20.0, |l| {
            let legs = self.legs(l, self.curve);
            legs.prot - spread * legs.annuity
        })
    }

    /// Upfront (fraction) of a coupon contract at quoted `spread`, and the hazard.
    fn upfront(
        &self,
        spread: f64,
        coupon: f64,
        curve: &ZeroCurve,
    ) -> Result<(f64, f64), PricingError> {
        let l = self.hazard(spread)?;
        let legs = self.legs(l, curve);
        Ok((legs.prot - coupon * legs.annuity, l))
    }
}

/// Prices one CDS.
///
/// # Errors
/// [`PricingError::BadInput`] for an input out of range, [`PricingError::NoSolution`]
/// when no spread gives the upfront.
pub fn price(
    trade: &CdsTrade,
    quote: CdsQuote,
    curve: &ZeroCurve,
) -> Result<CdsPrice, PricingError> {
    if !(0.0..1.0).contains(&trade.recovery) {
        return Err(PricingError::BadInput("recovery between 0 and 1"));
    }
    if !(1..=30).contains(&trade.tenor_years) {
        return Err(PricingError::BadInput("tenor 1-30 years"));
    }
    if !(trade.notional.is_finite() && trade.notional > 0.0) {
        return Err(PricingError::BadInput("notional"));
    }
    if !(trade.coupon_bp.is_finite() && (0.0..10_000.0).contains(&trade.coupon_bp)) {
        return Err(PricingError::BadInput("coupon_bp"));
    }
    let maturity = cds_maturity(trade.trade, trade.tenor_years).ok_or(PricingError::Calendar)?;
    let step_in = trade
        .trade
        .checked_add(1.days())
        .map_err(|_| PricingError::Calendar)?;
    let sched = schedule(trade.trade, maturity);
    let accrual_start = sched.first().map_or(trade.trade, |p| p.0);
    let accrued_days = super::days(accrual_start, step_in).max(0);
    let model = Model {
        trade: trade.trade,
        step_in,
        maturity,
        sched,
        recovery: trade.recovery,
        curve,
        accrued: f64::from(accrued_days) / 360.0,
    };
    let coupon = trade.coupon_bp / 1e4;
    let quoted = match quote {
        CdsQuote::SpreadBp(s) => {
            if !(s.is_finite() && s > 0.0 && s < 10_000.0) {
                return Err(PricingError::BadInput("spread_bp between 0 and 10000"));
            }
            s / 1e4
        }
        CdsQuote::UpfrontPct(u) => {
            if !(u.is_finite() && u > -100.0 && u < 100.0) {
                return Err(PricingError::BadInput("upfront_pct between -100 and 100"));
            }
            let target = u / 100.0;
            solve_increasing(1e-6, 0.5, |s| {
                model.upfront(s, coupon, curve).map_or(f64::NAN, |x| x.0) - target
            })?
        }
    };
    let (up, lambda) = model.upfront(quoted, coupon, curve)?;
    let legs = model.legs(lambda, curve);
    let n = trade.notional;
    let sign = if trade.buy { 1.0 } else { -1.0 };
    let (up_cs, _) = model.upfront(quoted + 1e-4, coupon, curve)?;
    let bumped = curve.bumped(1.0);
    let legs_ir = model.legs(lambda, &bumped);
    let up_ir = legs_ir.prot - coupon * legs_ir.annuity;
    let accrued_amount = coupon * model.accrued * n;
    let mut years = Vec::new();
    let mut prev = 1.0;
    for y in 1..=trade.tenor_years {
        let Some(d) = cds_maturity(trade.trade, y) else {
            continue;
        };
        let t = act365(trade.trade, d);
        let s = (-lambda * t).exp();
        years.push(CdsYear {
            year: y,
            date: d,
            survival: s,
            default_cum: 1.0 - s,
            default_marginal: prev - s,
            df: curve.df(t),
        });
        prev = s;
    }
    let t_mat = act365(trade.trade, maturity);
    Ok(CdsPrice {
        maturity,
        accrual_start,
        step_in,
        cash_settle: super::add_weekdays(trade.trade, 3),
        quoted_spread_bp: quoted * 1e4,
        par_spread_bp: if legs.annuity > 0.0 {
            legs.prot / legs.annuity * 1e4
        } else {
            f64::NAN
        },
        upfront_pct: up * 100.0,
        upfront_amount: up * n * sign,
        clean_price: 100.0 - up * 100.0,
        accrued_days,
        accrued_amount: accrued_amount * sign,
        cash_settlement: (up * n - accrued_amount) * sign,
        hazard_rate: lambda,
        credit_triangle: quoted / (1.0 - trade.recovery),
        rpv01: legs.annuity * n * 1e-4,
        cs01: (up_cs - up) * n * sign,
        ir01: (up_ir - up) * n * sign,
        jump_to_default: sign * (n * (1.0 - trade.recovery) - up * n),
        default_prob_maturity: 1.0 - (-lambda * t_mat).exp(),
        years,
    })
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;

    fn d(s: &str) -> Date {
        s.parse().unwrap()
    }

    fn trade(buy: bool) -> CdsTrade {
        CdsTrade {
            trade: d("2026-12-10"),
            tenor_years: 5,
            coupon_bp: 100.0,
            recovery: 0.4,
            notional: 10_000_000.0,
            buy,
        }
    }

    #[test]
    fn imm_dates_and_maturity_roll() {
        assert_eq!(imm_on_or_before(d("2026-12-10")), d("2026-09-20"));
        assert_eq!(imm_on_or_before(d("2026-12-20")), d("2026-12-20"));
        assert_eq!(imm_on_or_before(d("2026-02-01")), d("2025-12-20"));
        assert_eq!(cds_maturity(d("2026-12-10"), 5), Some(d("2031-12-20")));
        assert_eq!(cds_maturity(d("2026-03-19"), 5), Some(d("2030-12-20")));
        assert_eq!(cds_maturity(d("2026-03-20"), 5), Some(d("2031-06-20")));
    }

    #[test]
    fn spread_at_coupon_has_no_upfront_and_par_equals_quote() {
        let c = ZeroCurve::flat(0.04).unwrap();
        let p = price(&trade(true), CdsQuote::SpreadBp(100.0), &c).unwrap();
        assert!(p.upfront_pct.abs() < 1e-8, "{}", p.upfront_pct);
        assert!((p.par_spread_bp - 100.0).abs() < 1e-6);
        // Credit triangle: hazard ≈ s / (1 − R).
        assert!(
            (p.hazard_rate - 0.01 / 0.6).abs() < 2e-4,
            "{}",
            p.hazard_rate
        );
        assert_eq!(p.maturity, d("2031-12-20"));
        assert_eq!(p.accrued_days, 82);
    }

    #[test]
    fn wider_spread_costs_upfront_and_roundtrips() {
        let c = ZeroCurve::flat(0.04).unwrap();
        let p = price(&trade(true), CdsQuote::SpreadBp(250.0), &c).unwrap();
        // ≈ (s − c) × risky duration (~4.4 years).
        assert!(
            p.upfront_pct > 5.5 && p.upfront_pct < 7.5,
            "{}",
            p.upfront_pct
        );
        assert!((p.clean_price - (100.0 - p.upfront_pct)).abs() < 1e-12);
        assert!(p.cs01 > 0.0 && p.ir01 < 0.0 && p.rpv01 > 0.0);
        assert!(p.jump_to_default > 0.0);
        let back = price(&trade(true), CdsQuote::UpfrontPct(p.upfront_pct), &c).unwrap();
        assert!((back.quoted_spread_bp - 250.0).abs() < 1e-6);
        let sell = price(&trade(false), CdsQuote::SpreadBp(250.0), &c).unwrap();
        assert!((sell.upfront_amount + p.upfront_amount).abs() < 1e-6);
        let y = &p.years;
        assert_eq!(y.len(), 5);
        assert!(y.windows(2).all(|w| w[1].survival < w[0].survival));
    }

    #[test]
    fn rejects_bad_inputs() {
        let c = ZeroCurve::flat(0.04).unwrap();
        let mut t = trade(true);
        t.recovery = 1.0;
        assert!(price(&t, CdsQuote::SpreadBp(100.0), &c).is_err());
        assert!(price(&trade(true), CdsQuote::SpreadBp(-1.0), &c).is_err());
    }
}
