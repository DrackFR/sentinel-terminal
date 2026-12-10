//! `SDIAG`: statistical diagnostics of one series (a security's transformed closes):
//! distribution (moments, Jarque–Bera, D'Agostino K²), tails (empirical VaR/ES vs normal,
//! Hill index), dependence (ACF of x and x² with Ljung–Box / McLeod–Li) and memory
//! (Hurst R/S with the Anis–Lloyd–Peters correction, Lo–MacKinlay variance ratios,
//! ADF and KPSS).

use jiff::civil::Date;

use super::math::{
    chi2_sf, ln_gamma, mean, normal_quantile, sd, skew_kurt, t_two_sided_p, z_two_sided_p,
};
use crate::charts::{normal_cdf, Bin};

/// Transform of a close series.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Transform {
    /// Log returns.
    Ret,
    /// Simple returns.
    Pct,
    /// First difference.
    Diff,
    /// The level itself.
    Level,
}

/// `closes` transformed (returns and differences are dated at their second close).
#[must_use]
pub fn transform(closes: &[(Date, f64)], t: Transform) -> Vec<(Date, f64)> {
    match t {
        Transform::Level => closes.to_vec(),
        _ => closes
            .windows(2)
            .map(|w| {
                let v = match t {
                    Transform::Ret => (w[1].1 / w[0].1).ln(),
                    Transform::Pct => w[1].1 / w[0].1 - 1.0,
                    _ => w[1].1 - w[0].1,
                };
                (w[1].0, v)
            })
            .filter(|p| p.1.is_finite())
            .collect(),
    }
}

/// One line of the diagnostics table.
#[derive(Debug, Clone, PartialEq)]
pub struct DiagStat {
    pub section: &'static str,
    pub name: String,
    pub value: Option<f64>,
    pub p: Option<f64>,
    pub reading: String,
}

fn stat(
    section: &'static str,
    name: &str,
    value: Option<f64>,
    p: Option<f64>,
    reading: impl Into<String>,
) -> DiagStat {
    DiagStat {
        section,
        name: name.to_owned(),
        value,
        p,
        reading: reading.into(),
    }
}

fn reject(p: Option<f64>, yes: &str, no: &str) -> String {
    match p {
        Some(p) if p < 0.05 => format!("{yes} (p < 5%)"),
        Some(_) => format!("{no} (p ≥ 5%)"),
        None => "—".to_owned(),
    }
}

/// Histogram of `xs` in `bins` equal-width bins with the count a fitted normal expects.
#[must_use]
pub fn histogram(xs: &[f64], bins: usize) -> Vec<Bin> {
    let (Some(m), Some(s)) = (mean(xs), sd(xs)) else {
        return Vec::new();
    };
    let lo = xs.iter().copied().fold(f64::INFINITY, f64::min);
    let hi = xs.iter().copied().fold(f64::NEG_INFINITY, f64::max);
    if hi.is_nan() || lo.is_nan() || hi <= lo || bins == 0 {
        return Vec::new();
    }
    let w = (hi - lo) / bins as f64;
    let mut out: Vec<Bin> = (0..bins)
        .map(|i| {
            let a = lo + w * i as f64;
            let b = a + w;
            Bin {
                lo: a,
                hi: b,
                count: 0,
                normal: if s > 0.0 {
                    xs.len() as f64 * (normal_cdf((b - m) / s) - normal_cdf((a - m) / s))
                } else {
                    0.0
                },
            }
        })
        .collect();
    for x in xs {
        let i = (((x - lo) / w) as usize).min(bins - 1);
        out[i].count += 1;
    }
    out
}

/// One ACF lag: autocorrelation of x and of x², with the cumulative Ljung–Box Q to this lag.
#[derive(Debug, Clone, PartialEq)]
pub struct AcfRow {
    pub lag: usize,
    pub acf: Option<f64>,
    pub acf_sq: Option<f64>,
    pub q: Option<f64>,
    pub q_p: Option<f64>,
    pub q_sq: Option<f64>,
    pub q_sq_p: Option<f64>,
}

fn acf(xs: &[f64], lags: usize) -> Vec<Option<f64>> {
    let n = xs.len();
    let Some(m) = mean(xs) else {
        return vec![None; lags];
    };
    let c0: f64 = xs.iter().map(|x| (x - m).powi(2)).sum();
    (1..=lags)
        .map(|k| {
            (k < n && c0 > 0.0)
                .then(|| (k..n).map(|t| (xs[t] - m) * (xs[t - k] - m)).sum::<f64>() / c0)
        })
        .collect()
}

/// The ACF table up to `lags`.
#[must_use]
pub fn acf_table(xs: &[f64], lags: usize) -> Vec<AcfRow> {
    let n = xs.len() as f64;
    let sq: Vec<f64> = xs.iter().map(|x| x * x).collect();
    let (a, b) = (acf(xs, lags), acf(&sq, lags));
    let (mut q, mut qs) = (Some(0.0), Some(0.0));
    (0..lags)
        .map(|i| {
            let k = (i + 1) as f64;
            q = q.zip(a[i]).map(|(q, r)| q + r * r / (n - k));
            qs = qs.zip(b[i]).map(|(q, r)| q + r * r / (n - k));
            let q_n = q.map(|v| v * n * (n + 2.0));
            let qs_n = qs.map(|v| v * n * (n + 2.0));
            AcfRow {
                lag: i + 1,
                acf: a[i],
                acf_sq: b[i],
                q: q_n,
                q_p: q_n.and_then(|v| chi2_sf(v, k)),
                q_sq: qs_n,
                q_sq_p: qs_n.and_then(|v| chi2_sf(v, k)),
            }
        })
        .collect()
}

/// Rescaled range of one block.
fn rs(block: &[f64]) -> Option<f64> {
    let m = mean(block)?;
    let s = {
        let n = block.len() as f64;
        (block.iter().map(|x| (x - m).powi(2)).sum::<f64>() / n).sqrt()
    };
    let (mut cum, mut lo, mut hi) = (0.0, 0.0_f64, 0.0_f64);
    for x in block {
        cum += x - m;
        lo = lo.min(cum);
        hi = hi.max(cum);
    }
    (s > 0.0).then(|| (hi - lo) / s)
}

/// Anis–Lloyd–Peters expected R/S of white noise for block size `n`.
fn rs_expected(n: usize) -> f64 {
    let nf = n as f64;
    let sum: f64 = (1..n).map(|i| ((nf - i as f64) / i as f64).sqrt()).sum();
    let front = if n <= 340 {
        (ln_gamma((nf - 1.0) / 2.0) - ln_gamma(nf / 2.0)).exp() / std::f64::consts::PI.sqrt()
    } else {
        1.0 / (nf * std::f64::consts::FRAC_PI_2).sqrt()
    };
    (nf - 0.5) / nf * front * sum
}

fn slope(xs: &[f64], ys: &[f64]) -> Option<f64> {
    let (mx, my) = (mean(xs)?, mean(ys)?);
    let sxx: f64 = xs.iter().map(|x| (x - mx).powi(2)).sum();
    (sxx > 0.0).then(|| {
        xs.iter()
            .zip(ys)
            .map(|(x, y)| (x - mx) * (y - my))
            .sum::<f64>()
            / sxx
    })
}

/// Hurst exponent by R/S over log-spaced block sizes, the ALP expected exponent and the
/// corrected value `0.5 + H − H_expected`.
#[must_use]
pub fn hurst_rs(xs: &[f64]) -> Option<(f64, f64, f64)> {
    let n = xs.len();
    if n < 64 {
        return None;
    }
    let mut sizes: Vec<usize> = Vec::new();
    let mut s = 10.0_f64;
    while (s as usize) <= n / 2 {
        let v = s as usize;
        if sizes.last() != Some(&v) {
            sizes.push(v);
        }
        s *= 1.5;
    }
    let (mut lx, mut ly, mut le) = (Vec::new(), Vec::new(), Vec::new());
    for &size in &sizes {
        let vals: Vec<f64> = xs.chunks_exact(size).filter_map(rs).collect();
        if let Some(m) = mean(&vals) {
            if m > 0.0 {
                lx.push((size as f64).ln());
                ly.push(m.ln());
                le.push(rs_expected(size).ln());
            }
        }
    }
    if lx.len() < 3 {
        return None;
    }
    let h = slope(&lx, &ly)?;
    let he = slope(&lx, &le)?;
    Some((h, he, 0.5 + h - he))
}

/// Lo–MacKinlay variance ratio of `q`-period sums with the heteroskedasticity-robust z*.
#[must_use]
pub fn variance_ratio(xs: &[f64], q: usize) -> Option<(f64, f64)> {
    let n = xs.len();
    if q < 2 || n < 4 * q {
        return None;
    }
    let m = mean(xs)?;
    let d: Vec<f64> = xs.iter().map(|x| x - m).collect();
    let var1: f64 = d.iter().map(|x| x * x).sum::<f64>() / (n - 1) as f64;
    let sums: Vec<f64> = d.windows(q).map(|w| w.iter().sum::<f64>()).collect();
    let mq = (q * (n - q + 1)) as f64 * (1.0 - q as f64 / n as f64);
    let varq: f64 = sums.iter().map(|s| s * s).sum::<f64>() / mq;
    if var1 <= 0.0 {
        return None;
    }
    let vr = varq / var1;
    let denom: f64 = d.iter().map(|x| x * x).sum::<f64>().powi(2);
    let theta: f64 = (1..q)
        .map(|j| {
            let delta = n as f64
                * (j..n)
                    .map(|t| d[t] * d[t] * d[t - j] * d[t - j])
                    .sum::<f64>()
                / denom;
            (2.0 * (q - j) as f64 / q as f64).powi(2) * delta
        })
        .sum();
    (theta > 0.0).then(|| (vr, (vr - 1.0) / theta.sqrt()))
}

/// Augmented Dickey–Fuller t-statistic (constant, `lags` lagged differences).
#[must_use]
pub fn adf(xs: &[f64], lags: usize) -> Option<f64> {
    let n = xs.len();
    if n < lags + 20 {
        return None;
    }
    let dx: Vec<f64> = xs.windows(2).map(|w| w[1] - w[0]).collect();
    let rows: Vec<(f64, Vec<f64>)> = (lags..dx.len())
        .map(|t| {
            let mut r = vec![xs[t]];
            r.extend((1..=lags).map(|l| dx[t - l]));
            (dx[t], r)
        })
        .collect();
    let y: Vec<f64> = rows.iter().map(|r| r.0).collect();
    let cols: Vec<Vec<f64>> = (0..=lags)
        .map(|j| rows.iter().map(|r| r.1[j]).collect())
        .collect();
    let names: Vec<String> = (0..=lags).map(|j| format!("x{j}")).collect();
    let fit = super::reg::ols(&y, &cols, &names, true, super::reg::CovType::Classic)?;
    fit.coefs.get(1).and_then(|c| c.t)
}

/// KPSS level-stationarity statistic (Bartlett long-run variance, `4·(n/100)^¼` lags).
#[must_use]
pub fn kpss(xs: &[f64]) -> Option<f64> {
    let n = xs.len();
    if n < 20 {
        return None;
    }
    let m = mean(xs)?;
    let e: Vec<f64> = xs.iter().map(|x| x - m).collect();
    let lags = (4.0 * (n as f64 / 100.0).powf(0.25)) as usize;
    let nf = n as f64;
    let mut lrv: f64 = e.iter().map(|x| x * x).sum::<f64>() / nf;
    for l in 1..=lags.min(n - 1) {
        let w = 1.0 - l as f64 / (lags as f64 + 1.0);
        lrv += 2.0 * w * (l..n).map(|t| e[t] * e[t - l]).sum::<f64>() / nf;
    }
    if lrv <= 0.0 {
        return None;
    }
    let mut s = 0.0;
    let mut ss = 0.0;
    for x in &e {
        s += x;
        ss += s * s;
    }
    Some(ss / (nf * nf * lrv))
}

/// Hill tail index of the left tail (losses) with `k` order statistics.
#[must_use]
pub fn hill(xs: &[f64], k: usize) -> Option<f64> {
    let mut losses: Vec<f64> = xs.iter().filter(|x| **x < 0.0).map(|x| -x).collect();
    losses.sort_by(|a, b| b.total_cmp(a));
    if k < 20 || losses.len() <= k {
        return None;
    }
    let xk = losses[k];
    if xk <= 0.0 {
        return None;
    }
    let s: f64 = losses[..k].iter().map(|x| (x / xk).ln()).sum::<f64>() / k as f64;
    (s > 0.0).then(|| 1.0 / s)
}

/// The full diagnostics table of `xs`. `hill_k` overrides the Hill k (default 5 % of n);
/// `returns_like` is false for a level series (the memory tests then read as warnings).
#[must_use]
pub fn diagnostics(xs: &[f64], hill_k: Option<usize>, returns_like: bool) -> Vec<DiagStat> {
    let mut out = Vec::new();
    let n = xs.len();
    let nf = n as f64;
    let (m, s) = (mean(xs), sd(xs));
    out.push(stat("Distribution", "Observations", Some(nf), None, ""));
    let t_mean = m
        .zip(s)
        .filter(|(_, s)| *s > 0.0)
        .map(|(m, s)| m / (s / nf.sqrt()));
    out.push(stat(
        "Distribution",
        "Mean",
        m,
        t_mean.and_then(|t| t_two_sided_p(t, nf - 1.0)),
        reject(
            t_mean.and_then(|t| t_two_sided_p(t, nf - 1.0)),
            "Mean differs from zero",
            "Mean not distinguishable from zero",
        ),
    ));
    out.push(stat("Distribution", "Standard deviation", s, None, ""));
    let sk = skew_kurt(xs);
    let se_s = (6.0 / nf).sqrt();
    let se_k = (24.0 / nf).sqrt();
    out.push(stat(
        "Distribution",
        "Skewness",
        sk.map(|v| v.0),
        sk.and_then(|v| z_two_sided_p(v.0 / se_s)),
        format!("normal-theory s.e. {se_s:.3}"),
    ));
    out.push(stat(
        "Distribution",
        "Excess kurtosis",
        sk.map(|v| v.1),
        sk.and_then(|v| z_two_sided_p(v.1 / se_k)),
        format!("normal-theory s.e. {se_k:.3}; > 0 = fat tails"),
    ));
    let jb = sk.map(|(a, b)| nf / 6.0 * (a * a + b * b / 4.0));
    let jb_p = jb.and_then(|v| chi2_sf(v, 2.0));
    out.push(stat(
        "Distribution",
        "Jarque–Bera",
        jb,
        jb_p,
        reject(jb_p, "Not normal", "Normality not rejected"),
    ));
    // D'Agostino K² from the skewness and kurtosis z-scores.
    let k2 = sk.and_then(|(g1, g2)| {
        if n < 20 {
            return None;
        }
        let y = g1 * ((nf + 1.0) * (nf + 3.0) / (6.0 * (nf - 2.0))).sqrt();
        let b2 = 3.0 * (nf * nf + 27.0 * nf - 70.0) * (nf + 1.0) * (nf + 3.0)
            / ((nf - 2.0) * (nf + 5.0) * (nf + 7.0) * (nf + 9.0));
        let w2 = -1.0 + (2.0 * (b2 - 1.0)).sqrt();
        let delta = 1.0 / (0.5 * w2.ln()).sqrt();
        let alpha = (2.0 / (w2 - 1.0)).sqrt();
        let zs = delta * (y / alpha + ((y / alpha).powi(2) + 1.0).sqrt()).ln();
        let kurt = g2 + 3.0;
        let e = 3.0 * (nf - 1.0) / (nf + 1.0);
        let var =
            24.0 * nf * (nf - 2.0) * (nf - 3.0) / ((nf + 1.0).powi(2) * (nf + 3.0) * (nf + 5.0));
        let x = (kurt - e) / var.sqrt();
        let beta = 6.0 * (nf * nf - 5.0 * nf + 2.0) / ((nf + 7.0) * (nf + 9.0))
            * (6.0 * (nf + 3.0) * (nf + 5.0) / (nf * (nf - 2.0) * (nf - 3.0))).sqrt();
        let a = 6.0 + 8.0 / beta * (2.0 / beta + (1.0 + 4.0 / (beta * beta)).sqrt());
        let term = (1.0 - 2.0 / a) / (1.0 + x * (2.0 / (a - 4.0)).sqrt());
        let zk = ((1.0 - 2.0 / (9.0 * a)) - term.cbrt()) / (2.0 / (9.0 * a)).sqrt();
        let k2 = zs * zs + zk * zk;
        k2.is_finite().then_some(k2)
    });
    let k2_p = k2.and_then(|v| chi2_sf(v, 2.0));
    out.push(stat(
        "Distribution",
        "D'Agostino K²",
        k2,
        k2_p,
        reject(k2_p, "Not normal", "Normality not rejected"),
    ));

    // Tails.
    let mut sorted = xs.to_vec();
    sorted.sort_by(f64::total_cmp);
    for (a, label) in [(0.01, "1%"), (0.05, "5%")] {
        let k = ((a * nf).ceil() as usize).max(1).min(n);
        if n >= 20 {
            let var_l = sorted[k - 1];
            let es_l = mean(&sorted[..k]);
            let var_r = sorted[n - k];
            let es_r = mean(&sorted[n - k..]);
            let z = normal_quantile(a);
            let nv_l = m.zip(s).map(|(m, s)| m + z * s);
            let nv_r = m.zip(s).map(|(m, s)| m - z * s);
            out.push(stat(
                "Tails",
                &format!("VaR {label} left"),
                Some(var_l),
                None,
                format!("normal {}", fmt(nv_l)),
            ));
            out.push(stat("Tails", &format!("ES {label} left"), es_l, None, ""));
            out.push(stat(
                "Tails",
                &format!("VaR {label} right"),
                Some(var_r),
                None,
                format!("normal {}", fmt(nv_r)),
            ));
            out.push(stat("Tails", &format!("ES {label} right"), es_r, None, ""));
        }
    }
    let k = hill_k.unwrap_or((0.05 * nf) as usize);
    let h = hill(xs, k);
    out.push(stat(
        "Tails",
        "Hill index (left)",
        h,
        None,
        match h {
            Some(a) if a < 2.0 => format!("k = {k}; α < 2: infinite variance-like tail"),
            Some(a) if a < 4.0 => format!("k = {k}; α < 4: fat tail (normal is ∞)"),
            Some(_) => format!("k = {k}; thin tail"),
            None => "needs ≥ 20 tail values".to_owned(),
        },
    ));

    // Dependence (summary at lag 10).
    let acf = acf_table(xs, 10);
    if let Some(last) = acf.last() {
        out.push(stat(
            "Dependence",
            "Ljung–Box Q(10)",
            last.q,
            last.q_p,
            reject(last.q_p, "Autocorrelated", "No autocorrelation detected"),
        ));
        out.push(stat(
            "Dependence",
            "McLeod–Li Q²(10)",
            last.q_sq,
            last.q_sq_p,
            reject(
                last.q_sq_p,
                "ARCH effects (volatility clusters)",
                "No ARCH effects detected",
            ),
        ));
    }

    // Memory and stationarity.
    let warn = if returns_like {
        ""
    } else {
        " — meaningless on levels; use returns"
    };
    if let Some((h, he, hc)) = hurst_rs(xs) {
        out.push(stat(
            "Memory",
            "Hurst R/S",
            Some(h),
            None,
            format!("white-noise expectation {he:.3}{warn}"),
        ));
        out.push(stat(
            "Memory",
            "Hurst (ALP-corrected)",
            Some(hc),
            None,
            format!(
                "{}{warn}",
                if hc > 0.55 {
                    "persistent"
                } else if hc < 0.45 {
                    "anti-persistent"
                } else {
                    "close to a random walk"
                }
            ),
        ));
    }
    for q in [2usize, 5, 10] {
        if let Some((vr, z)) = variance_ratio(xs, q) {
            let p = z_two_sided_p(z);
            out.push(stat(
                "Memory",
                &format!("Variance ratio q={q}"),
                Some(vr),
                p,
                format!(
                    "z* {z:.2}; {}{warn}",
                    reject(p, "not a random walk", "random walk not rejected")
                ),
            ));
        }
    }
    let lags = (12.0 * (nf / 100.0).powf(0.25)) as usize;
    let adf_t = adf(xs, lags.min(12));
    out.push(stat(
        "Memory",
        "ADF t (constant)",
        adf_t,
        None,
        match adf_t {
            Some(t) if t < -2.86 => "Unit root rejected at 5% (stationary; crit. −2.86)".to_owned(),
            Some(_) => "Unit root not rejected at 5% (crit. −2.86)".to_owned(),
            None => "—".to_owned(),
        },
    ));
    let kp = kpss(xs);
    out.push(stat(
        "Memory",
        "KPSS (level)",
        kp,
        None,
        match kp {
            Some(v) if v > 0.463 => "Stationarity rejected at 5% (crit. 0.463)".to_owned(),
            Some(_) => "Stationarity not rejected at 5% (crit. 0.463)".to_owned(),
            None => "—".to_owned(),
        },
    ));
    out
}

fn fmt(v: Option<f64>) -> String {
    v.map_or_else(|| "—".to_owned(), |x| format!("{x:.4}"))
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;

    use crate::quant::test_noise::noise;

    #[test]
    fn white_noise_reads_as_white_noise() {
        let x = noise(2_000, 7);
        let (h, _, hc) = hurst_rs(&x).unwrap();
        assert!((0.4..0.7).contains(&h), "{h}");
        assert!((0.35..0.65).contains(&hc), "{hc}");
        let (vr, _) = variance_ratio(&x, 5).unwrap();
        assert!((vr - 1.0).abs() < 0.15, "{vr}");
        assert!(adf(&x, 2).unwrap() < -10.0);
        assert!(kpss(&x).unwrap() < 0.463);
        let table = acf_table(&x, 10);
        assert!(table[9].q_p.unwrap() > 0.001);
        let stats = diagnostics(&x, None, true);
        let jb = stats.iter().find(|s| s.name == "Jarque–Bera").unwrap();
        assert!(jb.p.unwrap() > 0.001);
        assert!(stats.iter().any(|s| s.name == "VaR 1% left"));
    }

    #[test]
    fn a_random_walk_has_a_unit_root() {
        let mut c = 0.0;
        let walk: Vec<f64> = noise(1_000, 3)
            .into_iter()
            .map(|e| {
                c += e;
                c
            })
            .collect();
        assert!(adf(&walk, 2).unwrap() > -2.86);
        assert!(kpss(&walk).unwrap() > 0.463);
    }

    #[test]
    fn histogram_counts_every_value() {
        let x = noise(500, 1);
        let h = histogram(&x, 20);
        assert_eq!(h.iter().map(|b| b.count as usize).sum::<usize>(), 500);
        assert!((h.iter().map(|b| b.normal).sum::<f64>() - 500.0).abs() < 10.0);
    }
}
