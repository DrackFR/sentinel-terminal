//! A zero curve: continuously compounded zero rates at times in years (the caller picks
//! the time basis: Act/365 for USD, DU/252 for BRL), linear in time between knots and
//! flat outside them.

/// A zero curve.
#[derive(Debug, Clone, PartialEq)]
pub struct ZeroCurve {
    /// `(t years, continuous zero rate)`, sorted, `t > 0`.
    pts: Vec<(f64, f64)>,
}

impl ZeroCurve {
    /// A curve from `(t, continuous zero)` knots; `None` without a usable knot.
    #[must_use]
    pub fn new(pts: Vec<(f64, f64)>) -> Option<Self> {
        let mut pts: Vec<(f64, f64)> = pts
            .into_iter()
            .filter(|(t, z)| t.is_finite() && z.is_finite() && *t > 0.0)
            .collect();
        pts.sort_by(|a, b| a.0.total_cmp(&b.0));
        pts.dedup_by(|a, b| (a.0 - b.0).abs() < 1e-12);
        (!pts.is_empty()).then_some(Self { pts })
    }

    /// A flat curve at an annual effective `rate` (fraction).
    #[must_use]
    pub fn flat(rate: f64) -> Option<Self> {
        (rate > -1.0)
            .then(|| Self::new(vec![(1.0, rate.ln_1p())]))
            .flatten()
    }

    /// A curve from `(t, annual effective zero rate)` knots (fractions).
    #[must_use]
    pub fn from_annual(pts: &[(f64, f64)]) -> Option<Self> {
        Self::new(
            pts.iter()
                .filter(|(_, r)| *r > -1.0)
                .map(|(t, r)| (*t, r.ln_1p()))
                .collect(),
        )
    }

    /// Bootstraps a semiannual par curve `(years, par yield fraction)` (US Treasury
    /// constant maturities): up to one year a yield is a bond-equivalent zero, beyond it
    /// a semiannual par bond priced at 100 on a half-year grid (par yields linear in
    /// time between the given tenors).
    #[must_use]
    pub fn from_par_semiannual(par: &[(f64, f64)]) -> Option<Self> {
        let mut par: Vec<(f64, f64)> = par
            .iter()
            .copied()
            .filter(|(t, y)| t.is_finite() && y.is_finite() && *t > 0.0)
            .collect();
        par.sort_by(|a, b| a.0.total_cmp(&b.0));
        let last = par.last()?.0;
        let y_at = |t: f64| linear(&par, t);
        let mut pts: Vec<(f64, f64)> = par
            .iter()
            .filter(|(t, _)| *t < 0.5)
            .map(|(t, y)| (*t, 2.0 * (y / 2.0).ln_1p()))
            .collect();
        let mut dfs: Vec<f64> = Vec::new();
        let n = (last * 2.0).ceil() as usize;
        for k in 1..=n {
            let t = k as f64 * 0.5;
            let y = y_at(t);
            let df = if t <= 1.0 {
                (1.0 + y / 2.0).powf(-2.0 * t)
            } else {
                let c = y / 2.0;
                (1.0 - c * dfs.iter().sum::<f64>()) / (1.0 + c)
            };
            if !(df.is_finite() && df > 0.0) {
                break;
            }
            dfs.push(df);
            pts.push((t, -df.ln() / t));
        }
        Self::new(pts)
    }

    /// The knots.
    #[must_use]
    pub fn points(&self) -> &[(f64, f64)] {
        &self.pts
    }

    /// Continuous zero rate at `t`.
    #[must_use]
    pub fn zero(&self, t: f64) -> f64 {
        linear(&self.pts, t)
    }

    /// Annual effective zero rate at `t`.
    #[must_use]
    pub fn annual(&self, t: f64) -> f64 {
        self.zero(t).exp_m1()
    }

    /// Discount factor at `t` (1 at or before 0).
    #[must_use]
    pub fn df(&self, t: f64) -> f64 {
        if t <= 0.0 {
            1.0
        } else {
            (-self.zero(t) * t).exp()
        }
    }

    /// The curve with every knot's annual effective rate moved by `bp` basis points.
    #[must_use]
    pub fn bumped(&self, bp: f64) -> Self {
        Self {
            pts: self
                .pts
                .iter()
                .map(|(t, z)| (*t, (z.exp() + bp / 1e4).max(1e-9).ln()))
                .collect(),
        }
    }
}

/// Linear interpolation on sorted `(x, y)` knots, flat outside.
fn linear(pts: &[(f64, f64)], x: f64) -> f64 {
    let Some(first) = pts.first() else {
        return 0.0;
    };
    if x <= first.0 {
        return first.1;
    }
    for w in pts.windows(2) {
        let (a, b) = (w[0], w[1]);
        if x <= b.0 {
            return a.1 + (b.1 - a.1) * (x - a.0) / (b.0 - a.0);
        }
    }
    pts.last().map_or(first.1, |p| p.1)
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;

    #[test]
    fn flat_and_bumped() {
        let c = ZeroCurve::flat(0.05).unwrap();
        assert!((c.df(2.0) - 1.05f64.powi(-2)).abs() < 1e-12);
        assert!((c.annual(7.0) - 0.05).abs() < 1e-12);
        let b = c.bumped(1.0);
        assert!((b.annual(3.0) - 0.0501).abs() < 1e-12);
        assert_eq!(c.df(-1.0), 1.0);
    }

    #[test]
    fn par_bootstrap_reprices_par_bonds() {
        let par = [
            (0.25, 0.045),
            (1.0, 0.043),
            (2.0, 0.042),
            (5.0, 0.041),
            (10.0, 0.044),
        ];
        let c = ZeroCurve::from_par_semiannual(&par).unwrap();
        // A 5-year 4.1 % semiannual bond prices at 100 on the curve.
        let pv: f64 = (1..=10)
            .map(|k| {
                let t = f64::from(k) * 0.5;
                (2.05 + if k == 10 { 100.0 } else { 0.0 }) * c.df(t)
            })
            .sum();
        assert!((pv - 100.0).abs() < 1e-9, "{pv}");
        // A flat par curve gives a flat zero curve.
        let flat = ZeroCurve::from_par_semiannual(&[(1.0, 0.04), (30.0, 0.04)]).unwrap();
        assert!((flat.zero(20.0) - 2.0 * 0.02f64.ln_1p()).abs() < 1e-9);
    }
}
