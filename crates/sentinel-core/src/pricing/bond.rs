//! `YASQ` (PersonalBB `qlbonds.py`, "theoretical value"): a bond's value on a curve
//! beside its market yield, with the Z-spread that reconciles the two, duration,
//! convexity and DV01. Not BVAL: no dealer quotes.
//!
//! * **US fixed coupon** (street convention): coupons every `12/freq` months back from
//!   the maturity, accrued on actual days of the period, yield compounded `freq` times a
//!   year with a fractional first period. Curve times Act/365 from settlement; the
//!   Z-spread is a continuous spread over the zero curve.
//! * **Brazil LTN / NTN-F** (DU/252, ANBIMA calendar): flows of the STN engine
//!   ([`crate::rates_br`]) discounted on the B3 pré curve at each flow's calendar days;
//!   the Z-spread is added to the curve's annual rates.

use jiff::civil::Date;

use super::curve::ZeroCurve;
use super::{act365, add_months, days, solve_increasing, PricingError};
use crate::rates_br::{self, rate_at, BondKind, Vertex};

/// One cash flow of a valued bond.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BondFlow {
    pub date: Date,
    /// Time used for discounting: Act/365 years (US) or DU (Brazil).
    pub time: f64,
    pub amount: f64,
    /// Curve zero rate at the flow (annual effective, fraction).
    pub curve_rate: f64,
    pub df: f64,
    pub pv: f64,
}

/// A bond valued on a curve.
#[derive(Debug, Clone, PartialEq)]
pub struct BondValue {
    /// Market clean price (US: % of face; Brazil: PU in R$).
    pub clean: f64,
    pub dirty: f64,
    pub accrued: f64,
    /// Market yield (fraction).
    pub ytm: f64,
    /// Theoretical clean price on the curve.
    pub theoretical_clean: f64,
    /// Yield of the theoretical price.
    pub theoretical_ytm: f64,
    /// Market over curve, basis points.
    pub z_spread_bp: f64,
    pub modified_duration: f64,
    pub macaulay_duration: f64,
    pub convexity: f64,
    /// Price change for −1 bp of yield, per 100 face (US) or per PU (Brazil).
    pub dv01: f64,
    pub flows: Vec<BondFlow>,
}

/// The US market quote: clean price (% of face) or yield (fraction).
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum UsQuote {
    Price(f64),
    Yield(f64),
}

/// A US fixed-coupon bond.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct UsBond {
    pub settle: Date,
    pub maturity: Date,
    /// Annual coupon, fraction.
    pub coupon: f64,
    /// Coupons a year: 1, 2, 4 or 12.
    pub freq: i32,
}

impl UsBond {
    /// `(previous coupon, future coupon dates)`.
    fn dates(&self) -> Result<(Date, Vec<Date>), PricingError> {
        let step = 12 / self.freq;
        let mut out = Vec::new();
        let mut k = 0;
        loop {
            let d = add_months(self.maturity, -step * k).ok_or(PricingError::Calendar)?;
            if d <= self.settle {
                out.reverse();
                return Ok((d, out));
            }
            out.push(d);
            k += 1;
            if k > 2_000 {
                return Err(PricingError::BadInput("maturity too far"));
            }
        }
    }

    /// Values the bond on `curve` at the market `quote`.
    ///
    /// # Errors
    /// [`PricingError`].
    pub fn value(&self, quote: UsQuote, curve: &ZeroCurve) -> Result<BondValue, PricingError> {
        if ![1, 2, 4, 12].contains(&self.freq) {
            return Err(PricingError::BadInput("freq is 1, 2, 4 or 12"));
        }
        if !(self.coupon.is_finite() && (0.0..1.0).contains(&self.coupon)) {
            return Err(PricingError::BadInput("coupon"));
        }
        if self.maturity <= self.settle {
            return Err(PricingError::BadInput("settlement on or after maturity"));
        }
        let (prev, dates) = self.dates()?;
        let next = *dates.first().ok_or(PricingError::BadInput("no coupon"))?;
        let f = f64::from(self.freq);
        let w0 = f64::from(days(prev, self.settle)) / f64::from(days(prev, next).max(1));
        let c = self.coupon / f * 100.0;
        let accrued = c * w0;
        let cfs: Vec<(Date, f64, f64)> = dates
            .iter()
            .enumerate()
            .map(|(i, d)| {
                let amt = c + if *d == self.maturity { 100.0 } else { 0.0 };
                (*d, (1.0 - w0) + i as f64, amt)
            })
            .collect();
        let dirty_at =
            |y: f64| -> f64 { cfs.iter().map(|(_, v, a)| a / (1.0 + y / f).powf(*v)).sum() };
        let ytm_of = |dirty: f64| solve_increasing(-0.9, 2.0, |y| dirty - dirty_at(y));
        let (ytm, dirty) = match quote {
            UsQuote::Yield(y) => {
                if !(y.is_finite() && y > -0.9 && y < 2.0) {
                    return Err(PricingError::BadInput("ytm"));
                }
                (y, dirty_at(y))
            }
            UsQuote::Price(p) => {
                if !(p.is_finite() && p > 0.0 && p < 1_000.0) {
                    return Err(PricingError::BadInput("price"));
                }
                let dirty = p + accrued;
                (ytm_of(dirty)?, dirty)
            }
        };
        let base = 1.0 + ytm / f;
        let mac = cfs
            .iter()
            .map(|(_, v, a)| v / f * a / base.powf(*v))
            .sum::<f64>()
            / dirty;
        let conv = cfs
            .iter()
            .map(|(_, v, a)| a * v * (v + 1.0) / base.powf(v + 2.0))
            .sum::<f64>()
            / (f * f * dirty);
        let modified = mac / base;
        let flows: Vec<BondFlow> = cfs
            .iter()
            .map(|(d, _, a)| {
                let t = act365(self.settle, *d);
                let df = curve.df(t);
                BondFlow {
                    date: *d,
                    time: t,
                    amount: *a,
                    curve_rate: curve.annual(t),
                    df,
                    pv: a * df,
                }
            })
            .collect();
        let th_dirty: f64 = flows.iter().map(|x| x.pv).sum();
        let z = solve_increasing(-0.5, 0.5, |s| {
            dirty
                - flows
                    .iter()
                    .map(|x| x.amount * (-(curve.zero(x.time) + s) * x.time).exp())
                    .sum::<f64>()
        })?;
        Ok(BondValue {
            clean: dirty - accrued,
            dirty,
            accrued,
            ytm,
            theoretical_clean: th_dirty - accrued,
            theoretical_ytm: ytm_of(th_dirty)?,
            z_spread_bp: z * 1e4,
            modified_duration: modified,
            macaulay_duration: mac,
            convexity: conv,
            dv01: modified * dirty / 1e4,
            flows,
        })
    }
}

/// The Brazilian market quote: rate (% p.a.) or PU.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum BrQuote {
    Rate(f64),
    Pu(f64),
}

/// Values an LTN or NTN-F settling on `settle` on the B3 pré curve `pre` (vertices
/// counted from `curve_date`).
///
/// # Errors
/// [`PricingError`].
pub fn br_value(
    kind: BondKind,
    maturity: Date,
    settle: Date,
    quote: BrQuote,
    curve_date: Date,
    pre: &[Vertex],
) -> Result<BondValue, PricingError> {
    if !matches!(kind, BondKind::Ltn | BondKind::NtnF) {
        return Err(PricingError::BadInput("LTN or NTN-F (the pré curve)"));
    }
    let err = |e: rates_br::BondError| match e {
        rates_br::BondError::Matured => PricingError::BadInput("settlement on or after maturity"),
        rates_br::BondError::Calendar => PricingError::Calendar,
        rates_br::BondError::BadNumber => PricingError::BadInput("rate or price out of range"),
    };
    let rate = match quote {
        BrQuote::Rate(r) => r,
        BrQuote::Pu(p) => rates_br::rate_from_price(kind, maturity, settle, p).map_err(err)?,
    };
    let market = rates_br::price(kind, maturity, settle, rate, None).map_err(err)?;
    let pu = market.pu.ok_or(PricingError::BadInput("no PU"))?;
    let mut flows = Vec::new();
    let mut rates = Vec::new();
    for f in &market.flows {
        let (r, _, _) = rate_at(pre, days(curve_date, f.date)).ok_or(PricingError::OutsideCurve)?;
        let r = r / 100.0;
        let du = f64::from(f.du);
        let df = (1.0 + r).powf(-du / 252.0);
        rates.push(r);
        flows.push(BondFlow {
            date: f.date,
            time: du,
            amount: f.cf,
            curve_rate: r,
            df,
            pv: f.cf * df,
        });
    }
    let at = |s: f64| -> f64 {
        flows
            .iter()
            .zip(&rates)
            .map(|(x, r)| x.amount * (1.0 + r + s).powf(-x.time / 252.0))
            .sum()
    };
    let th = at(0.0);
    let z = solve_increasing(-0.5, 0.5, |s| pu - at(s))?;
    let th_rate = rates_br::rate_from_price(kind, maturity, settle, th).map_err(err)?;
    let (up, down) = (at(z + 1e-4), at(z - 1e-4));
    let modified = (down - up) / (2.0 * 1e-4 * pu);
    let convexity = (down + up - 2.0 * pu) / (1e-8 * pu);
    Ok(BondValue {
        clean: pu,
        dirty: pu,
        accrued: 0.0,
        ytm: rate / 100.0,
        theoretical_clean: th,
        theoretical_ytm: th_rate / 100.0,
        z_spread_bp: z * 1e4,
        modified_duration: modified,
        macaulay_duration: market.macaulay,
        convexity,
        dv01: (down - up) / 2.0,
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
    fn us_bond_at_par_and_on_a_flat_curve() {
        let b = UsBond {
            settle: d("2026-12-15"),
            maturity: d("2031-12-15"),
            coupon: 0.045,
            freq: 2,
        };
        let c = ZeroCurve::flat(0.045).unwrap();
        let v = b.value(UsQuote::Yield(0.045), &c).unwrap();
        assert!((v.clean - 100.0).abs() < 1e-9, "{}", v.clean);
        assert!(v.accrued.abs() < 1e-12);
        assert!(v.modified_duration > 4.3 && v.modified_duration < 4.5);
        // A 4.5 % annual curve is a bit below 4.5 % semiannual: the theoretical price is
        // above par and the market trades at a positive Z-spread.
        assert!(v.theoretical_clean > 100.0);
        assert!(
            v.z_spread_bp > 0.0 && v.z_spread_bp < 10.0,
            "{}",
            v.z_spread_bp
        );
        let p = b.value(UsQuote::Price(v.clean), &c).unwrap();
        assert!((p.ytm - 0.045).abs() < 1e-10);
        let mid = UsBond {
            settle: d("2027-03-15"),
            ..b
        };
        let m = mid.value(UsQuote::Yield(0.045), &c).unwrap();
        assert!(
            (m.accrued - 2.25 * 90.0 / 182.0).abs() < 1e-9,
            "{}",
            m.accrued
        );
    }

    #[test]
    fn ltn_on_its_own_flat_curve_has_no_spread() {
        let settle = d("2026-12-11");
        let pre: Vec<Vertex> = vec![(1, 1, 13.5), (3650, 2500, 13.5)];
        let v = br_value(
            BondKind::Ltn,
            d("2031-01-01"),
            settle,
            BrQuote::Rate(13.5),
            d("2026-12-10"),
            &pre,
        )
        .unwrap();
        assert!(v.z_spread_bp.abs() < 0.5, "{}", v.z_spread_bp);
        assert!((v.theoretical_ytm - 0.135).abs() < 1e-4);
        let wide = br_value(
            BondKind::Ltn,
            d("2031-01-01"),
            settle,
            BrQuote::Rate(14.0),
            d("2026-12-10"),
            &pre,
        )
        .unwrap();
        assert!(
            (wide.z_spread_bp - 50.0).abs() < 1.0,
            "{}",
            wide.z_spread_bp
        );
        assert!(wide.dv01 > 0.0 && wide.modified_duration > 3.0);
        let f = br_value(
            BondKind::NtnF,
            d("2031-01-01"),
            settle,
            BrQuote::Rate(13.5),
            d("2026-12-10"),
            &pre,
        )
        .unwrap();
        assert!(f.flows.len() >= 9);
        assert!(br_value(
            BondKind::NtnB,
            d("2031-01-01"),
            settle,
            BrQuote::Rate(6.0),
            d("2026-12-10"),
            &pre
        )
        .is_err());
    }
}
