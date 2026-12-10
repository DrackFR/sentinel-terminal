//! `SWPM` (PersonalBB `qlswaps.py`): swap value, par rate, DV01 and cash flows.
//!
//! * **DI × pré** (B3 convention): one exchange at maturity. Fixed leg
//!   `N·(1+K)^(DU/252)`; the DI leg is projected by the pré curve as `N / DF(T)`;
//!   `PV(pay fixed) = N·[1/DF(T) − (1+K)^(DU/252)]·DF(T)`, par rate = the curve's rate at
//!   `T`. DV01 = PV change for +1 bp on every curve vertex. Spot-starting only.
//! * **Fixed × compounded overnight (SOFR OIS)**: annual Act/360 periods rolled back
//!   from the maturity (a short front stub), start T+2 weekdays, payment on the period
//!   end (no payment lag), projection and discounting on one curve: the floating leg is
//!   worth `DF(start) − DF(end)`, par = that over the fixed annuity, DV01 = the fixed
//!   leg's value of 1 bp.

use jiff::civil::Date;

use super::curve::ZeroCurve;
use super::{act360, act365, add_months, add_weekdays, following, PricingError};
use crate::calendar::Anbima;
use crate::rates_br::{rate_at, Vertex};

/// One cash flow row.
#[derive(Debug, Clone, PartialEq)]
pub struct SwapFlow {
    pub date: Date,
    pub leg: &'static str,
    pub accrual: Option<f64>,
    /// Rate of the period (fraction): fixed, or the projected floating rate.
    pub rate: Option<f64>,
    /// Signed amount for the chosen side.
    pub amount: f64,
    pub df: f64,
    pub pv: f64,
}

/// A valued swap.
#[derive(Debug, Clone, PartialEq)]
pub struct SwapValue {
    pub start: Date,
    pub maturity: Date,
    /// Business days (DI × pré only).
    pub du: Option<i32>,
    /// Fixed rate used (fraction).
    pub fixed_rate: f64,
    pub par_rate: f64,
    pub pv: f64,
    pub dv01: f64,
    pub fixed_leg_pv: f64,
    pub float_leg_pv: f64,
    pub df_maturity: f64,
    pub flows: Vec<SwapFlow>,
}

fn check_notional(n: f64) -> Result<(), PricingError> {
    if n.is_finite() && n > 0.0 {
        Ok(())
    } else {
        Err(PricingError::BadInput("notional"))
    }
}

/// DI × pré on the B3 pré curve `pre` (vertices counted from `curve_date`), spot
/// starting on `curve_date`. `fixed` (fraction) defaults to the par rate.
///
/// # Errors
/// [`PricingError`].
pub fn di_pre(
    curve_date: Date,
    pre: &[Vertex],
    maturity: Date,
    notional: f64,
    fixed: Option<f64>,
    pay_fixed: bool,
) -> Result<SwapValue, PricingError> {
    check_notional(notional)?;
    if maturity <= curve_date {
        return Err(PricingError::BadInput("maturity after the curve date"));
    }
    if fixed.is_some_and(|k| !(k.is_finite() && k > -0.5 && k < 2.0)) {
        return Err(PricingError::BadInput("fixed rate"));
    }
    let du = Anbima::business_days(curve_date, maturity).map_err(|_| PricingError::Calendar)?;
    if du <= 0 {
        return Err(PricingError::BadInput("maturity after the curve date"));
    }
    let dc = super::days(curve_date, maturity);
    let df_on = |pts: &[Vertex]| -> Result<f64, PricingError> {
        let (r, _, _) = rate_at(pts, dc).ok_or(PricingError::OutsideCurve)?;
        Ok((1.0 + r / 100.0).powf(-f64::from(du) / 252.0))
    };
    let df = df_on(pre)?;
    let par = df.powf(-252.0 / f64::from(du)) - 1.0;
    let k = fixed.unwrap_or(par);
    let sign = if pay_fixed { 1.0 } else { -1.0 };
    let fixed_amt = notional * (1.0 + k).powf(f64::from(du) / 252.0);
    let value = |df: f64| sign * (notional / df - fixed_amt) * df;
    let pv = value(df);
    let bumped: Vec<Vertex> = pre.iter().map(|(c, d, r)| (*c, *d, r + 0.01)).collect();
    let dv01 = value(df_on(&bumped)?) - pv;
    let float_amt = notional / df;
    Ok(SwapValue {
        start: curve_date,
        maturity,
        du: Some(du),
        fixed_rate: k,
        par_rate: par,
        pv,
        dv01,
        fixed_leg_pv: -sign * fixed_amt * df,
        float_leg_pv: sign * float_amt * df,
        df_maturity: df,
        flows: vec![
            SwapFlow {
                date: maturity,
                leg: "fixed",
                accrual: Some(f64::from(du) / 252.0),
                rate: Some(k),
                amount: -sign * fixed_amt,
                df,
                pv: -sign * fixed_amt * df,
            },
            SwapFlow {
                date: maturity,
                leg: "DI (projected)",
                accrual: Some(f64::from(du) / 252.0),
                rate: Some(par),
                amount: sign * float_amt,
                df,
                pv: sign * float_amt * df,
            },
        ],
    })
}

/// Fixed × compounded overnight on `curve` (times Act/365 from `trade`): `months` to
/// maturity from the T+2 start. `fixed` (fraction) defaults to the par rate.
///
/// # Errors
/// [`PricingError`].
pub fn ois(
    trade: Date,
    curve: &ZeroCurve,
    months: i32,
    notional: f64,
    fixed: Option<f64>,
    pay_fixed: bool,
) -> Result<SwapValue, PricingError> {
    check_notional(notional)?;
    if !(1..=600).contains(&months) {
        return Err(PricingError::BadInput("tenor 1 month to 50 years"));
    }
    if fixed.is_some_and(|k| !(k.is_finite() && k > -0.5 && k < 2.0)) {
        return Err(PricingError::BadInput("fixed rate"));
    }
    let start = add_weekdays(trade, 2);
    let end = add_months(start, months).ok_or(PricingError::Calendar)?;
    // Period ends rolled back from the maturity every 12 months.
    let mut ends = vec![end];
    let mut k = 1;
    while let Some(d) = add_months(end, -12 * k) {
        if d <= start {
            break;
        }
        ends.push(d);
        k += 1;
    }
    ends.reverse();
    let t = |d: Date| act365(trade, d);
    let mut periods = Vec::new();
    let mut a = start;
    for e in ends {
        let (pa, pe) = (following(a), following(e));
        periods.push((pa, pe, act360(pa, pe)));
        a = e;
    }
    let value = |c: &ZeroCurve, k: Option<f64>| {
        let annuity: f64 = periods.iter().map(|(_, e, tau)| tau * c.df(t(*e))).sum();
        let (s, e) = (
            periods.first().map_or(start, |p| p.0),
            periods.last().map_or(end, |p| p.1),
        );
        let float = c.df(t(s)) - c.df(t(e));
        let par = if annuity > 0.0 {
            float / annuity
        } else {
            f64::NAN
        };
        let k = k.unwrap_or(par);
        (annuity, float, par, k)
    };
    let (annuity, float, par, kk) = value(curve, fixed);
    let sign = if pay_fixed { 1.0 } else { -1.0 };
    let pv = sign * notional * (float - kk * annuity);
    let mut flows = Vec::new();
    for (a, e, tau) in &periods {
        let df = curve.df(t(*e));
        let fwd = (curve.df(t(*a)) / df - 1.0) / tau;
        flows.push(SwapFlow {
            date: *e,
            leg: "fixed",
            accrual: Some(*tau),
            rate: Some(kk),
            amount: -sign * notional * kk * tau,
            df,
            pv: -sign * notional * kk * tau * df,
        });
        flows.push(SwapFlow {
            date: *e,
            leg: "SOFR (projected)",
            accrual: Some(*tau),
            rate: Some(fwd),
            amount: sign * notional * fwd * tau,
            df,
            pv: sign * notional * fwd * tau * df,
        });
    }
    Ok(SwapValue {
        start,
        maturity: end,
        du: None,
        fixed_rate: kk,
        par_rate: par,
        pv,
        dv01: notional * annuity * 1e-4,
        fixed_leg_pv: -sign * notional * kk * annuity,
        float_leg_pv: sign * notional * float,
        df_maturity: curve.df(t(end)),
        flows,
    })
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;

    fn d(s: &str) -> Date {
        s.parse().unwrap()
    }

    #[test]
    fn di_pre_at_par_is_worth_zero() {
        let date = d("2026-12-10");
        let pre: Vec<Vertex> = vec![
            (1, 1, 14.9),
            (365, 250, 14.2),
            (730, 501, 13.6),
            (1826, 1250, 13.4),
        ];
        let par = di_pre(date, &pre, d("2028-12-11"), 10_000_000.0, None, true).unwrap();
        assert!(par.pv.abs() < 1e-6, "{}", par.pv);
        assert!(
            par.par_rate > 0.135 && par.par_rate < 0.137,
            "{}",
            par.par_rate
        );
        // Paying fixed below par gains; DV01 of a payer is positive (rates up, DI leg
        // up relative to the fixed leg... in value: receiver of DI gains).
        let cheap = di_pre(date, &pre, d("2028-12-11"), 10_000_000.0, Some(0.12), true).unwrap();
        assert!(cheap.pv > 0.0);
        assert!(cheap.dv01 > 0.0, "{}", cheap.dv01);
        let rec = di_pre(date, &pre, d("2028-12-11"), 10_000_000.0, Some(0.12), false).unwrap();
        assert!((rec.pv + cheap.pv).abs() < 1e-6);
        assert!(di_pre(date, &pre, d("2040-01-02"), 1.0, None, true).is_err());
    }

    #[test]
    fn ois_par_and_dv01() {
        let c = ZeroCurve::flat(0.04).unwrap();
        let s = ois(d("2026-12-10"), &c, 60, 10_000_000.0, None, true).unwrap();
        assert!(s.pv.abs() < 1e-6);
        // Annual Act/360 par on a 4 % annual-effective curve ≈ 4 % × 360/365.
        assert!(
            (s.par_rate - 0.04 * 360.0 / 365.0).abs() < 2e-4,
            "{}",
            s.par_rate
        );
        assert!(s.dv01 > 4_000.0 && s.dv01 < 5_000.0, "{}", s.dv01);
        assert_eq!(s.flows.len(), 10);
        let off = ois(d("2026-12-10"), &c, 60, 10_000_000.0, Some(0.05), true).unwrap();
        assert!(off.pv < 0.0);
        let stub = ois(d("2026-12-10"), &c, 18, 1.0, None, false).unwrap();
        assert_eq!(stub.flows.len(), 4);
    }
}
