//! Option maths of batch K (`OPTA`, the B3 side of `OMON`/`OVD`, `FUTOPT`): Black-Scholes-
//! Merton price, implied volatility by bisection, gamma, max pain and gamma exposure.
//! Pure functions (PersonalBB `options.py` / `optagg.py`, re-derived).

/// Standard normal CDF (Abramowitz–Stegun 7.1.26 via `erf`, |error| < 1.5e-7).
#[must_use]
pub fn norm_cdf(x: f64) -> f64 {
    let t = 1.0 / (1.0 + 0.327_591_1 * x.abs() / std::f64::consts::SQRT_2);
    let y = 1.0
        - (((((1.061_405_429 * t - 1.453_152_027) * t) + 1.421_413_741) * t - 0.284_496_736) * t
            + 0.254_829_592)
            * t
            * (-(x * x) / 2.0).exp();
    if x >= 0.0 {
        0.5 * (1.0 + y)
    } else {
        0.5 * (1.0 - y)
    }
}

/// Standard normal PDF.
#[must_use]
pub fn norm_pdf(x: f64) -> f64 {
    (-(x * x) / 2.0).exp() / (2.0 * std::f64::consts::PI).sqrt()
}

/// European BSM price (`r`, `q` continuous, `t` in years, `vol` annual).
#[must_use]
pub fn bsm_price(call: bool, s: f64, k: f64, t: f64, r: f64, q: f64, vol: f64) -> f64 {
    if t <= 0.0 || vol <= 0.0 {
        let intrinsic = if call { s - k } else { k - s };
        return intrinsic.max(0.0);
    }
    let st = vol * t.sqrt();
    let d1 = ((s / k).ln() + (r - q + vol * vol / 2.0) * t) / st;
    let d2 = d1 - st;
    if call {
        s * (-q * t).exp() * norm_cdf(d1) - k * (-r * t).exp() * norm_cdf(d2)
    } else {
        k * (-r * t).exp() * norm_cdf(-d2) - s * (-q * t).exp() * norm_cdf(-d1)
    }
}

/// BSM gamma (per unit of the underlying).
#[must_use]
pub fn bsm_gamma(s: f64, k: f64, t: f64, r: f64, q: f64, vol: f64) -> Option<f64> {
    if !(s > 0.0 && k > 0.0 && t > 0.0 && vol > 0.0) {
        return None;
    }
    let st = vol * t.sqrt();
    let d1 = ((s / k).ln() + (r - q + vol * vol / 2.0) * t) / st;
    let g = (-q * t).exp() * norm_pdf(d1) / (s * st);
    g.is_finite().then_some(g)
}

/// BSM delta.
#[must_use]
pub fn bsm_delta(call: bool, s: f64, k: f64, t: f64, r: f64, q: f64, vol: f64) -> Option<f64> {
    if !(s > 0.0 && k > 0.0 && t > 0.0 && vol > 0.0) {
        return None;
    }
    let st = vol * t.sqrt();
    let d1 = ((s / k).ln() + (r - q + vol * vol / 2.0) * t) / st;
    let e = (-q * t).exp();
    Some(if call {
        e * norm_cdf(d1)
    } else {
        e * (norm_cdf(d1) - 1.0)
    })
}

/// Implied volatility by bisection in `[0.5 %, 500 %]`; `None` when the price is outside
/// the no-arbitrage band (below intrinsic or above the bound).
#[must_use]
pub fn implied_vol(call: bool, price: f64, s: f64, k: f64, t: f64, r: f64, q: f64) -> Option<f64> {
    if !(price > 0.0 && s > 0.0 && k > 0.0 && t > 0.0) {
        return None;
    }
    let (mut lo, mut hi) = (0.005_f64, 5.0_f64);
    let f = |v: f64| bsm_price(call, s, k, t, r, q, v) - price;
    let (flo, fhi) = (f(lo), f(hi));
    if flo > 0.0 || fhi < 0.0 {
        return None;
    }
    for _ in 0..100 {
        let mid = (lo + hi) / 2.0;
        if f(mid) > 0.0 {
            hi = mid;
        } else {
            lo = mid;
        }
        if hi - lo < 1e-6 {
            break;
        }
    }
    let v = (lo + hi) / 2.0;
    (v.is_finite() && v > 0.0051 && v < 4.99).then_some(v)
}

/// One option position of a chain for the aggregates.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Leg {
    pub call: bool,
    pub strike: f64,
    pub open_interest: f64,
    pub volume: f64,
    pub gamma: Option<f64>,
    pub iv: Option<f64>,
}

/// The strike that minimises the total intrinsic value paid to option holders at
/// expiry (max pain), over the listed strikes.
#[must_use]
pub fn max_pain(legs: &[Leg]) -> Option<f64> {
    let mut strikes: Vec<f64> = legs
        .iter()
        .filter(|l| l.open_interest > 0.0)
        .map(|l| l.strike)
        .collect();
    strikes.sort_by(f64::total_cmp);
    strikes.dedup();
    strikes
        .into_iter()
        .map(|at| {
            let pay: f64 = legs
                .iter()
                .map(|l| {
                    let intrinsic = if l.call { at - l.strike } else { l.strike - at };
                    intrinsic.max(0.0) * l.open_interest
                })
                .sum();
            (at, pay)
        })
        .min_by(|a, b| a.1.total_cmp(&b.1))
        .map(|(k, _)| k)
}

/// Gamma exposure of one leg in currency per 1 % move of the underlying, under the
/// usual dealer convention (dealers long the calls and short the puts customers hold):
/// `±gamma × OI × multiplier × spot² × 0.01` (calls positive, puts negative).
#[must_use]
pub fn gex(leg: &Leg, spot: f64, multiplier: f64) -> Option<f64> {
    let g = leg.gamma?;
    let v = g * leg.open_interest * multiplier * spot * spot * 0.01;
    Some(if leg.call { v } else { -v })
}

/// The strike where the cumulative net GEX (by ascending strike) changes sign nearest
/// the spot ("gamma flip"), from `(strike, net gex)` pairs sorted by strike.
#[must_use]
pub fn gamma_flip(by_strike: &[(f64, f64)], spot: f64) -> Option<f64> {
    let mut cum = 0.0;
    let mut prev: Option<(f64, f64)> = None;
    let mut best: Option<f64> = None;
    for (k, g) in by_strike {
        let next = cum + g;
        if let Some((pk, pc)) = prev {
            if (pc < 0.0) != (next < 0.0) && pc != 0.0 {
                // Linear between the two strikes.
                let w = pc.abs() / (pc.abs() + next.abs());
                let x = pk + (k - pk) * w;
                if best.is_none_or(|b| (x - spot).abs() < (b - spot).abs()) {
                    best = Some(x);
                }
            }
        }
        cum = next;
        prev = Some((*k, cum));
    }
    best
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::float_cmp)]
    use super::*;

    #[test]
    fn iv_inverts_the_price() {
        let p = bsm_price(true, 100.0, 105.0, 0.25, 0.10, 0.0, 0.32);
        let iv = implied_vol(true, p, 100.0, 105.0, 0.25, 0.10, 0.0).unwrap();
        assert!((iv - 0.32).abs() < 1e-4);
        let p = bsm_price(false, 40.0, 38.0, 0.1, 0.13, 0.0, 0.45);
        assert!((implied_vol(false, p, 40.0, 38.0, 0.1, 0.13, 0.0).unwrap() - 0.45).abs() < 1e-4);
        // Below intrinsic: no IV.
        assert_eq!(implied_vol(true, 1.0, 100.0, 90.0, 0.5, 0.0, 0.0), None);
        assert!((norm_cdf(0.0) - 0.5).abs() < 1e-7);
    }

    #[test]
    fn max_pain_and_gex() {
        let leg = |call, strike, oi| Leg {
            call,
            strike,
            open_interest: oi,
            volume: 0.0,
            gamma: Some(0.05),
            iv: None,
        };
        // Heavy calls at 110 and heavy puts at 90: pain is lowest in between.
        let legs = [
            leg(true, 110.0, 1000.0),
            leg(false, 90.0, 1000.0),
            leg(true, 100.0, 10.0),
            leg(false, 100.0, 10.0),
        ];
        assert_eq!(max_pain(&legs), Some(100.0));
        assert_eq!(
            gex(&legs[0], 100.0, 100.0),
            Some(0.05 * 1000.0 * 100.0 * 10_000.0 * 0.01)
        );
        assert!(gex(&legs[1], 100.0, 100.0).unwrap() < 0.0);
        let flip = gamma_flip(&[(90.0, -50.0), (100.0, 10.0), (110.0, 80.0)], 100.0).unwrap();
        assert!(flip > 100.0 && flip < 110.0);
    }
}
