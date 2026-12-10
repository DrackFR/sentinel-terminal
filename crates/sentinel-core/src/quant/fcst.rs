//! `FCST`: univariate forecasts of a close series: naive, drift, simple exponential
//! smoothing, Holt, damped Holt, the Theta method and an equal-weight ensemble (damped
//! Holt + Theta + drift). Parameters by least squares of one-step errors (Nelder–Mead);
//! 80 % / 95 % analytic intervals; rolling-origin back-test (MAE, RMSE, MAPE, MASE).

use super::math::{mean, nelder_mead, normal_quantile};

/// A forecasting model.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Model {
    Naive,
    Drift,
    Ses,
    Holt,
    Damped,
    Theta,
    Ensemble,
}

impl Model {
    pub const ALL: [Self; 7] = [
        Self::Naive,
        Self::Drift,
        Self::Ses,
        Self::Holt,
        Self::Damped,
        Self::Theta,
        Self::Ensemble,
    ];

    #[must_use]
    pub const fn code(self) -> &'static str {
        match self {
            Self::Naive => "NAIVE",
            Self::Drift => "DRIFT",
            Self::Ses => "SES",
            Self::Holt => "HOLT",
            Self::Damped => "DAMPED",
            Self::Theta => "THETA",
            Self::Ensemble => "ENS",
        }
    }

    #[must_use]
    pub fn from_code(s: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|m| m.code() == s)
    }
}

/// A point forecast with its intervals (on the fitted scale).
#[derive(Debug, Clone, PartialEq)]
pub struct Forecast {
    pub point: Vec<f64>,
    pub lo80: Vec<f64>,
    pub hi80: Vec<f64>,
    pub lo95: Vec<f64>,
    pub hi95: Vec<f64>,
    /// One-step residual s.d.
    pub sigma: f64,
}

fn sigma_of(errors: &[f64]) -> f64 {
    let n = errors.len().max(1) as f64;
    (errors.iter().map(|e| e * e).sum::<f64>() / n).sqrt()
}

/// Holt's linear method with damping `phi` (`phi = 1` undamped; `beta = 0` and no trend
/// is SES). Returns `(level, trend, one-step errors)`.
fn holt_run(y: &[f64], alpha: f64, beta: f64, phi: f64, trend: bool) -> (f64, f64, Vec<f64>) {
    let mut l = y[0];
    let mut b = if trend && y.len() > 1 {
        y[1] - y[0]
    } else {
        0.0
    };
    let mut errs = Vec::with_capacity(y.len());
    for &v in &y[1..] {
        let f = l + phi * b;
        errs.push(v - f);
        let nl = alpha * v + (1.0 - alpha) * f;
        if trend {
            b = beta * (nl - l) + (1.0 - beta) * phi * b;
        }
        l = nl;
    }
    (l, b, errs)
}

fn sigmoid(x: f64) -> f64 {
    1.0 / (1.0 + (-x).exp())
}

fn logit(p: f64) -> f64 {
    (p / (1.0 - p)).ln()
}

fn bands(point: Vec<f64>, sds: &[f64], sigma: f64) -> Forecast {
    let (z80, z95) = (-normal_quantile(0.10), -normal_quantile(0.025));
    let lo80 = point.iter().zip(sds).map(|(p, s)| p - z80 * s).collect();
    let hi80 = point.iter().zip(sds).map(|(p, s)| p + z80 * s).collect();
    let lo95 = point.iter().zip(sds).map(|(p, s)| p - z95 * s).collect();
    let hi95 = point.iter().zip(sds).map(|(p, s)| p + z95 * s).collect();
    Forecast {
        point,
        lo80,
        hi80,
        lo95,
        hi95,
        sigma,
    }
}

/// Fits `model` to `y` (≥ 10 values) and forecasts `h` steps.
#[must_use]
pub fn forecast(y: &[f64], model: Model, h: usize) -> Option<Forecast> {
    let n = y.len();
    if n < 10 || h == 0 || y.iter().any(|v| !v.is_finite()) {
        return None;
    }
    let last = y[n - 1];
    let hs: Vec<f64> = (1..=h).map(|k| k as f64).collect();
    Some(match model {
        Model::Naive => {
            let e: Vec<f64> = y.windows(2).map(|w| w[1] - w[0]).collect();
            let s = sigma_of(&e);
            bands(
                vec![last; h],
                &hs.iter().map(|k| s * k.sqrt()).collect::<Vec<_>>(),
                s,
            )
        }
        Model::Drift => {
            let d = (last - y[0]) / (n - 1) as f64;
            let e: Vec<f64> = y.windows(2).map(|w| w[1] - w[0] - d).collect();
            let s = sigma_of(&e);
            let t = (n - 1) as f64;
            bands(
                hs.iter().map(|k| last + d * k).collect(),
                &hs.iter()
                    .map(|k| s * (k * (1.0 + k / t)).sqrt())
                    .collect::<Vec<_>>(),
                s,
            )
        }
        Model::Ses | Model::Theta => {
            let (x, _) = nelder_mead(
                |p| sigma_of(&holt_run(y, sigmoid(p[0]), 0.0, 1.0, false).2),
                &[logit(0.5)],
                1.0,
                300,
            );
            let a = sigmoid(x[0]).clamp(1e-4, 0.9999);
            let (l, _, e) = holt_run(y, a, 0.0, 1.0, false);
            let s = sigma_of(&e);
            let sds: Vec<f64> = hs
                .iter()
                .map(|k| s * (1.0 + (k - 1.0) * a * a).sqrt())
                .collect();
            if model == Model::Ses {
                bands(vec![l; h], &sds, s)
            } else {
                // Hyndman–Billah: SES plus half the slope of the linear trend.
                let tm = (n as f64 - 1.0) / 2.0;
                let ym = mean(y)?;
                let sxx: f64 = (0..n).map(|i| (i as f64 - tm).powi(2)).sum();
                let b0 = (0..n).map(|i| (i as f64 - tm) * (y[i] - ym)).sum::<f64>() / sxx;
                let tail = (1.0 - a).powi(n as i32) / a;
                bands(
                    hs.iter()
                        .map(|k| l + b0 / 2.0 * ((k - 1.0) + 1.0 / a - tail))
                        .collect(),
                    &sds,
                    s,
                )
            }
        }
        Model::Holt | Model::Damped => {
            let damped = model == Model::Damped;
            let decode = |p: &[f64]| {
                let a = sigmoid(p[0]).clamp(1e-4, 0.9999);
                let b = sigmoid(p[1]).clamp(1e-4, 0.9999);
                let phi = if damped {
                    0.8 + 0.18 * sigmoid(p[2])
                } else {
                    1.0
                };
                (a, b, phi)
            };
            let x0: Vec<f64> = if damped {
                vec![logit(0.5), logit(0.1), 0.0]
            } else {
                vec![logit(0.5), logit(0.1)]
            };
            let (x, _) = nelder_mead(
                |p| {
                    let (a, b, phi) = decode(p);
                    sigma_of(&holt_run(y, a, b, phi, true).2)
                },
                &x0,
                1.0,
                800,
            );
            let (a, b, phi) = decode(&x);
            let (l, tr, e) = holt_run(y, a, b, phi, true);
            let s = sigma_of(&e);
            let mut points = Vec::with_capacity(h);
            let mut sds = Vec::with_capacity(h);
            let mut phis = 0.0;
            let mut var_acc = 1.0_f64;
            for k in 1..=h {
                phis += phi.powi(k as i32);
                points.push(l + phis * tr);
                sds.push(s * var_acc.sqrt());
                // c_k = α(1 + β·Σφ^i) for the next horizon.
                let c = a * (1.0 + b * phis);
                var_acc += c * c;
            }
            bands(points, &sds, s)
        }
        Model::Ensemble => {
            let parts: Vec<Forecast> = [Model::Damped, Model::Theta, Model::Drift]
                .into_iter()
                .filter_map(|m| forecast(y, m, h))
                .collect();
            if parts.is_empty() {
                return None;
            }
            let k = parts.len() as f64;
            let avg = |f: fn(&Forecast) -> &Vec<f64>| -> Vec<f64> {
                (0..h)
                    .map(|i| parts.iter().map(|p| f(p)[i]).sum::<f64>() / k)
                    .collect()
            };
            Forecast {
                point: avg(|p| &p.point),
                lo80: avg(|p| &p.lo80),
                hi80: avg(|p| &p.hi80),
                lo95: avg(|p| &p.lo95),
                hi95: avg(|p| &p.hi95),
                sigma: parts.iter().map(|p| p.sigma).sum::<f64>() / k,
            }
        }
    })
}

/// Back-test errors of a model (on the original scale).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Accuracy {
    pub origins: usize,
    pub mae: Option<f64>,
    pub rmse: Option<f64>,
    pub mape: Option<f64>,
    pub mase: Option<f64>,
}

/// Rolling-origin back-test: up to `max_origins` origins `n − h·k`, each fitted on the
/// data before it and scored on the next `h` values. `inv` maps the fitted scale back
/// (identity, or `exp` for a log fit).
#[must_use]
pub fn backtest(
    y: &[f64],
    model: Model,
    h: usize,
    max_origins: usize,
    inv: fn(f64) -> f64,
) -> Accuracy {
    let n = y.len();
    let mut errs: Vec<(f64, f64)> = Vec::new();
    let mut origins = 0;
    for k in 1..=max_origins {
        let Some(o) = n.checked_sub(h * k) else { break };
        if o < 30 {
            break;
        }
        let Some(f) = forecast(&y[..o], model, h) else {
            continue;
        };
        origins += 1;
        for (i, p) in f.point.iter().enumerate() {
            if let Some(a) = y.get(o + i) {
                errs.push((inv(*a), inv(*p)));
            }
        }
    }
    if errs.is_empty() {
        return Accuracy::default();
    }
    let ae: Vec<f64> = errs.iter().map(|(a, p)| (a - p).abs()).collect();
    let scale = mean(
        &y.windows(2)
            .map(|w| (inv(w[1]) - inv(w[0])).abs())
            .collect::<Vec<_>>(),
    );
    let mae = mean(&ae);
    let ape: Vec<f64> = errs
        .iter()
        .filter(|(a, _)| *a != 0.0)
        .map(|(a, p)| ((a - p) / a).abs() * 100.0)
        .collect();
    Accuracy {
        origins,
        mae,
        rmse: mean(
            &errs
                .iter()
                .map(|(a, p)| (a - p).powi(2))
                .collect::<Vec<_>>(),
        )
        .map(f64::sqrt),
        mape: mean(&ape),
        mase: mae.zip(scale).filter(|(_, s)| *s > 0.0).map(|(m, s)| m / s),
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;

    #[test]
    fn a_linear_trend_is_extrapolated_by_trend_models() {
        let y: Vec<f64> = (0..120)
            .map(|i| 10.0 + 0.5 * i as f64 + if i % 2 == 0 { 0.1 } else { -0.1 })
            .collect();
        let drift = forecast(&y, Model::Drift, 10).unwrap();
        assert!((drift.point[9] - (y[119] + 5.0)).abs() < 0.3);
        let holt = forecast(&y, Model::Holt, 10).unwrap();
        assert!(
            (holt.point[9] - (69.5 + 5.0)).abs() < 1.0,
            "{:?}",
            holt.point
        );
        let naive = forecast(&y, Model::Naive, 10).unwrap();
        assert!(naive.hi95[9] > naive.hi80[9] && naive.lo95[9] < naive.lo80[9]);
        assert!(naive.hi95[9] - naive.lo95[9] > naive.hi95[0] - naive.lo95[0]);
        for m in Model::ALL {
            let f = forecast(&y, m, 10).unwrap();
            assert_eq!(f.point.len(), 10, "{m:?}");
            assert!(f.point.iter().all(|p| p.is_finite()), "{m:?}");
        }
        let acc_drift = backtest(&y, Model::Drift, 10, 5, |v| v);
        let acc_naive = backtest(&y, Model::Naive, 10, 5, |v| v);
        assert_eq!(acc_drift.origins, 5);
        assert!(acc_drift.mase.unwrap() < acc_naive.mase.unwrap());
    }
}
