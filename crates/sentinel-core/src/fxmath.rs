//! FX maths of the PersonalBB parity batch T (`FRD`, `FXFM`, `FXFC`, `USD`, `LIQ`):
//! covered-interest-parity forwards, forward points and implied yields, realized and
//! EWMA volatility, lognormal price ranges and probabilities, and the reference forecast
//! models. Pure functions over plain numbers; the host feeds them official series and
//! labels every model output as such.
//!
//! Conventions (documented on the screens):
//! * rates are percentages per year; a currency's money-market basis is ACT/360 except
//!   GBP, AUD, NZD, CAD, HKD, SGD, ZAR (ACT/365) and BRL (business days, 252,
//!   compounded: a calendar day count is turned into business days as `days × 252 / 365`);
//! * up to one year a rate accrues simply on its basis; beyond one year it compounds
//!   annually over `days / 365` years;
//! * forwards are mid only: `F = S × growth(quote) / growth(base)`.

use crate::charts::normal_cdf;

/// Standard forward tenors: `(label, calendar days)`.
pub const FX_TENORS: [(&str, i64); 15] = [
    ("ON", 1),
    ("1W", 7),
    ("2W", 14),
    ("1M", 30),
    ("2M", 61),
    ("3M", 91),
    ("6M", 182),
    ("9M", 273),
    ("1Y", 365),
    ("18M", 547),
    ("2Y", 730),
    ("3Y", 1_095),
    ("5Y", 1_826),
    ("7Y", 2_557),
    ("10Y", 3_652),
];

/// Distribution horizons of `FXFM`: `(label, calendar days)`.
pub const FXFM_HORIZONS: [(&str, i64); 8] = [
    ("1W", 7),
    ("1M", 30),
    ("3M", 91),
    ("6M", 182),
    ("9M", 273),
    ("1Y", 365),
    ("18M", 547),
    ("2Y", 730),
];

/// A currency's money-market accrual basis.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Basis {
    Act360,
    Act365,
    /// Business days / 252, compounded (BRL).
    Bus252,
}

/// The basis of an ISO currency.
#[must_use]
pub fn basis_of(ccy: &str) -> Basis {
    match ccy {
        "BRL" => Basis::Bus252,
        "GBP" | "AUD" | "NZD" | "CAD" | "HKD" | "SGD" | "ZAR" => Basis::Act365,
        _ => Basis::Act360,
    }
}

/// Pips per unit of a pair's price (100 for JPY-quoted pairs, else 10,000).
#[must_use]
pub fn pip_factor(quote: &str) -> f64 {
    if quote == "JPY" {
        100.0
    } else {
        10_000.0
    }
}

/// The growth factor of one unit at `rate_pct` over `days` calendar days.
#[must_use]
pub fn growth(rate_pct: f64, days: i64, basis: Basis) -> f64 {
    let r = rate_pct / 100.0;
    let d = days.max(0) as f64;
    match basis {
        Basis::Bus252 => (1.0 + r).powf(d / 365.0),
        _ if days > 365 => (1.0 + r).powf(d / 365.0),
        Basis::Act360 => 1.0 + r * d / 360.0,
        Basis::Act365 => 1.0 + r * d / 365.0,
    }
}

/// The rate (% per year) whose growth over `days` is `g` (inverse of [`growth`]).
#[must_use]
pub fn rate_of_growth(g: f64, days: i64, basis: Basis) -> Option<f64> {
    if g.is_nan() || g <= 0.0 || days <= 0 {
        return None;
    }
    let d = days as f64;
    let r = match basis {
        Basis::Bus252 => g.powf(365.0 / d) - 1.0,
        _ if days > 365 => g.powf(365.0 / d) - 1.0,
        Basis::Act360 => (g - 1.0) * 360.0 / d,
        Basis::Act365 => (g - 1.0) * 365.0 / d,
    };
    Some(r * 100.0).filter(|x| x.is_finite())
}

/// A zero curve: `(calendar days, rate % per year)` points, interpolated linearly in
/// days and held flat outside the points.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Curve {
    pub points: Vec<(i64, f64)>,
}

impl Curve {
    /// A curve from points (sorted, non-finite dropped, one rate per day count).
    #[must_use]
    pub fn new(mut points: Vec<(i64, f64)>) -> Self {
        points.retain(|(d, r)| *d > 0 && r.is_finite());
        points.sort_by_key(|p| p.0);
        points.dedup_by_key(|p| p.0);
        Self { points }
    }

    /// No point.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.points.is_empty()
    }

    /// The rate at `days`.
    #[must_use]
    pub fn rate(&self, days: i64) -> Option<f64> {
        let first = self.points.first()?;
        let last = self.points.last()?;
        if days <= first.0 {
            return Some(first.1);
        }
        if days >= last.0 {
            return Some(last.1);
        }
        let i = self.points.iter().position(|p| p.0 >= days)?;
        let (d1, r1) = self.points[i];
        let (d0, r0) = self.points[i.checked_sub(1)?];
        Some(r0 + (r1 - r0) * (days - d0) as f64 / (d1 - d0) as f64)
    }
}

/// One forward point.
#[derive(Debug, Clone, PartialEq)]
pub struct FwdPoint {
    pub days: i64,
    pub base_rate: f64,
    pub quote_rate: f64,
    pub outright: f64,
    /// `(F − S) × pips`.
    pub points: f64,
    /// Annualised forward premium of the base currency, % (`(F/S − 1) × 365 / days`).
    pub premium_pct: f64,
}

/// The covered-parity forward of `base`/`quote` at `days`.
#[must_use]
pub fn forward(
    spot: f64,
    base: &str,
    quote: &str,
    base_curve: &Curve,
    quote_curve: &Curve,
    days: i64,
) -> Option<FwdPoint> {
    if spot.is_nan() || spot <= 0.0 || days <= 0 {
        return None;
    }
    let rb = base_curve.rate(days)?;
    let rq = quote_curve.rate(days)?;
    let gb = growth(rb, days, basis_of(base));
    let gq = growth(rq, days, basis_of(quote));
    if gb.is_nan() || gb <= 0.0 {
        return None;
    }
    let outright = spot * gq / gb;
    Some(FwdPoint {
        days,
        base_rate: rb,
        quote_rate: rq,
        outright,
        points: (outright - spot) * pip_factor(quote),
        premium_pct: (outright / spot - 1.0) * 365.0 / days as f64 * 100.0,
    })
    .filter(|p| p.outright.is_finite())
}

/// The base currency's yield implied by a traded outright `fwd` and the quote
/// currency's rate (the cross-currency basis shows as its gap to the base's own curve).
#[must_use]
pub fn implied_base_yield(
    spot: f64,
    fwd: f64,
    base: &str,
    quote_rate: f64,
    quote: &str,
    days: i64,
) -> Option<f64> {
    if !(spot > 0.0 && fwd > 0.0) {
        return None;
    }
    let gq = growth(quote_rate, days, basis_of(quote));
    rate_of_growth(spot * gq / fwd, days, basis_of(base))
}

/// Daily log returns of positive closes.
#[must_use]
pub fn log_returns(closes: &[f64]) -> Vec<f64> {
    closes
        .windows(2)
        .filter(|w| w[0] > 0.0 && w[1] > 0.0)
        .map(|w| (w[1] / w[0]).ln())
        .collect()
}

/// Annualised realized volatility (fraction) of the last `window` returns (sample sd ×
/// √252), `None` with fewer returns.
#[must_use]
pub fn realized_vol(returns: &[f64], window: usize) -> Option<f64> {
    if window < 2 || returns.len() < window {
        return None;
    }
    let tail = &returns[returns.len() - window..];
    let n = tail.len() as f64;
    let mean = tail.iter().sum::<f64>() / n;
    let var = tail.iter().map(|r| (r - mean).powi(2)).sum::<f64>() / (n - 1.0);
    Some((var * 252.0).sqrt()).filter(|v| v.is_finite())
}

/// The realized volatility of every rolling window (aligned with `returns`).
#[must_use]
pub fn rolling_vol(returns: &[f64], window: usize) -> Vec<Option<f64>> {
    (0..returns.len())
        .map(|i| realized_vol(&returns[..=i], window))
        .collect()
}

/// RiskMetrics EWMA volatility (fraction, annualised) with decay `lambda`, seeded by
/// the first 20 returns' variance.
#[must_use]
pub fn ewma_vol(returns: &[f64], lambda: f64) -> Option<f64> {
    if returns.len() < 21 || !(0.0..1.0).contains(&lambda) {
        return None;
    }
    let seed = &returns[..20];
    let mut var = seed.iter().map(|r| r * r).sum::<f64>() / 20.0;
    for r in &returns[20..] {
        var = lambda * var + (1.0 - lambda) * r * r;
    }
    Some((var * 252.0).sqrt()).filter(|v| v.is_finite())
}

/// Percentile rank (0–100) of `x` among `values` (ties count half).
#[must_use]
pub fn percentile_rank(values: &[f64], x: f64) -> Option<f64> {
    if values.is_empty() {
        return None;
    }
    let below = values.iter().filter(|v| **v < x).count() as f64;
    let equal = values.iter().filter(|v| **v == x).count() as f64;
    Some((below + equal / 2.0) / values.len() as f64 * 100.0)
}

/// The lognormal price range `[lo, hi]` of `±k` standard deviations around the forward
/// `center` over `t` years at volatility `vol` (fraction), with its probability mass.
#[must_use]
pub fn lognormal_range(center: f64, vol: f64, t: f64, k: f64) -> Option<(f64, f64, f64)> {
    if !(center > 0.0 && vol > 0.0 && t > 0.0 && k > 0.0) {
        return None;
    }
    let s = vol * t.sqrt();
    let mu = center.ln() - 0.5 * s * s;
    let lo = (mu - k * s).exp();
    let hi = (mu + k * s).exp();
    Some((lo, hi, normal_cdf(k) - normal_cdf(-k)))
}

/// `P(S_T > strike)` under a driftless-in-forward lognormal (`center` = the forward).
#[must_use]
pub fn prob_above(center: f64, vol: f64, t: f64, strike: f64) -> Option<f64> {
    if !(center > 0.0 && vol > 0.0 && t > 0.0 && strike > 0.0) {
        return None;
    }
    let s = vol * t.sqrt();
    let d2 = ((center / strike).ln() - 0.5 * s * s) / s;
    Some(normal_cdf(d2))
}

/// `P(lo < S_T < hi)`.
#[must_use]
pub fn prob_between(center: f64, vol: f64, t: f64, lo: f64, hi: f64) -> Option<f64> {
    if lo.is_nan() || hi.is_nan() || lo >= hi {
        return None;
    }
    Some((prob_above(center, vol, t, lo)? - prob_above(center, vol, t, hi)?).max(0.0))
}

/// Probability that the price touches `barrier` at some moment before `t` (reflection
/// principle on a driftless log price starting at `spot`; 1 when already through).
#[must_use]
pub fn prob_touch(spot: f64, vol: f64, t: f64, barrier: f64) -> Option<f64> {
    if !(spot > 0.0 && vol > 0.0 && t > 0.0 && barrier > 0.0) {
        return None;
    }
    let s = vol * t.sqrt();
    let x = (barrier / spot).ln().abs();
    Some((2.0 * (1.0 - normal_cdf(x / s))).clamp(0.0, 1.0))
}

/// The reference forecast models of `FXFC` (labelled "model" on screen), from monthly
/// averages oldest first: `(random walk, 12-month mean, 12-month momentum at h months)`.
#[must_use]
pub fn model_forecasts(monthly: &[f64], h_months: f64) -> (Option<f64>, Option<f64>, Option<f64>) {
    let last = monthly.last().copied();
    let mean12 =
        (monthly.len() >= 12).then(|| monthly[monthly.len() - 12..].iter().sum::<f64>() / 12.0);
    let momentum = (monthly.len() >= 13).then(|| {
        let past = monthly[monthly.len() - 13];
        let now = monthly[monthly.len() - 1];
        now * (now / past).powf(h_months / 12.0)
    });
    (last, mean12, momentum.filter(|x| x.is_finite()))
}

/// Median of values (`None` when empty).
#[must_use]
pub fn median(values: &[f64]) -> Option<f64> {
    let mut v: Vec<f64> = values.iter().copied().filter(|x| x.is_finite()).collect();
    if v.is_empty() {
        return None;
    }
    v.sort_by(f64::total_cmp);
    let n = v.len();
    Some(if n % 2 == 1 {
        v[n / 2]
    } else {
        (v[n / 2 - 1] + v[n / 2]) / 2.0
    })
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::float_cmp)]
    use super::*;

    fn close(a: f64, b: f64, tol: f64) -> bool {
        (a - b).abs() < tol
    }

    #[test]
    fn growth_and_its_inverse_round_trip_on_every_basis() {
        for basis in [Basis::Act360, Basis::Act365, Basis::Bus252] {
            for days in [1, 91, 365, 730, 3_652] {
                let g = growth(5.0, days, basis);
                assert!(close(rate_of_growth(g, days, basis).unwrap(), 5.0, 1e-9));
            }
        }
        assert!(close(growth(3.6, 360, Basis::Act360), 1.036, 1e-12));
    }

    #[test]
    fn covered_parity_forward_and_implied_yield() {
        let usd = Curve::new(vec![(30, 4.0), (365, 4.0)]);
        let brl = Curve::new(vec![(1, 15.0)]);
        // USDBRL: base USD, quote BRL; BRL rates higher → forward above spot.
        let f = forward(5.0, "USD", "BRL", &usd, &brl, 365).unwrap();
        let expect = 5.0 * 1.15 / (1.0 + 0.04 * 365.0 / 360.0);
        assert!(close(f.outright, expect, 1e-9));
        assert!(f.points > 0.0);
        let back = implied_base_yield(5.0, f.outright, "USD", 15.0, "BRL", 365).unwrap();
        assert!(close(back, 4.0, 1e-9));
        // Interpolation and flat ends.
        let c = Curve::new(vec![(30, 1.0), (90, 3.0)]);
        assert_eq!(c.rate(60), Some(2.0));
        assert_eq!(c.rate(1), Some(1.0));
        assert_eq!(c.rate(999), Some(3.0));
        assert_eq!(pip_factor("JPY"), 100.0);
    }

    #[test]
    fn volatility_ranges_and_probabilities() {
        let closes: Vec<f64> = (0..120)
            .map(|i| 5.0 * (1.0 + if i % 2 == 0 { 0.01 } else { -0.01 }))
            .collect();
        let r = log_returns(&closes);
        let v = realized_vol(&r, 21).unwrap();
        assert!(v > 0.2 && v < 0.4, "{v}");
        assert!(ewma_vol(&r, 0.94).unwrap() > 0.0);
        let (lo, hi, p) = lognormal_range(5.0, 0.15, 1.0, 1.0).unwrap();
        assert!(lo < 5.0 && hi > 5.0 && close(p, 0.6827, 1e-3));
        let above = prob_above(5.0, 0.15, 1.0, 5.0).unwrap();
        assert!(above < 0.5 && above > 0.45);
        let between = prob_between(5.0, 0.15, 1.0, lo, hi).unwrap();
        assert!(close(between, p, 1e-3));
        assert!(
            prob_touch(5.0, 0.15, 1.0, 5.5).unwrap() > prob_above(5.0, 0.15, 1.0, 5.5).unwrap()
        );
        assert_eq!(percentile_rank(&[1.0, 2.0, 3.0, 4.0], 3.0), Some(62.5));
    }

    #[test]
    fn reference_models() {
        let m: Vec<f64> = (0..13).map(|i| 100.0 + f64::from(i)).collect();
        let (rw, mean, mom) = model_forecasts(&m, 12.0);
        assert_eq!(rw, Some(112.0));
        assert_eq!(mean, Some(106.5));
        assert!(close(mom.unwrap(), 112.0 * 1.12, 1e-9));
        assert_eq!(median(&[3.0, 1.0, 2.0, 10.0]), Some(2.5));
    }
}
