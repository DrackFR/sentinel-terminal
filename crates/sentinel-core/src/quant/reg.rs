//! `REG`: ordinary least squares of y on one or more regressors with classic, White
//! (HC0/HC1/HC3) or Newey–West (HAC) standard errors, and residual diagnostics
//! (Durbin–Watson, Breusch–Pagan, Jarque–Bera, VIF, condition number).

use super::math::{
    chi2_sf, f_sf, invert, mean, skew_kurt, sym_eigenvalues, t_critical, t_two_sided_p, Mat,
};

/// Covariance estimator of the coefficients.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CovType {
    Classic,
    Hc0,
    Hc1,
    Hc3,
    /// Newey–West with this many lags (Bartlett weights).
    Hac(usize),
}

/// One coefficient row.
#[derive(Debug, Clone, PartialEq)]
pub struct Coef {
    pub name: String,
    pub coef: f64,
    pub se: Option<f64>,
    pub t: Option<f64>,
    pub p: Option<f64>,
    pub lo: Option<f64>,
    pub hi: Option<f64>,
    /// Variance inflation factor (regressors only, with 2+ regressors).
    pub vif: Option<f64>,
}

/// A fitted regression.
#[derive(Debug, Clone, PartialEq)]
pub struct OlsFit {
    pub coefs: Vec<Coef>,
    pub n: usize,
    pub k: usize,
    pub df: usize,
    pub r2: f64,
    pub adj_r2: f64,
    pub f: Option<f64>,
    pub f_p: Option<f64>,
    pub sigma: f64,
    pub loglik: f64,
    pub aic: f64,
    pub bic: f64,
    pub dw: Option<f64>,
    pub bp: Option<f64>,
    pub bp_p: Option<f64>,
    pub jb: Option<f64>,
    pub jb_p: Option<f64>,
    pub cond: Option<f64>,
    pub fitted: Vec<f64>,
    pub resid: Vec<f64>,
}

#[allow(clippy::needless_range_loop)]
fn xtx(x: &[Vec<f64>]) -> Mat {
    let k = x.first().map_or(0, Vec::len);
    let mut m = vec![vec![0.0; k]; k];
    for row in x {
        for i in 0..k {
            for j in i..k {
                m[i][j] += row[i] * row[j];
            }
        }
    }
    for i in 0..k {
        for j in 0..i {
            m[i][j] = m[j][i];
        }
    }
    m
}

fn mat_vec(m: &Mat, v: &[f64]) -> Vec<f64> {
    m.iter()
        .map(|r| r.iter().zip(v).map(|(a, b)| a * b).sum())
        .collect()
}

fn sandwich(inv: &Mat, meat: &Mat) -> Mat {
    let k = inv.len();
    let mut tmp = vec![vec![0.0; k]; k];
    for i in 0..k {
        for j in 0..k {
            tmp[i][j] = (0..k).map(|l| inv[i][l] * meat[l][j]).sum();
        }
    }
    let mut out = vec![vec![0.0; k]; k];
    for i in 0..k {
        for j in 0..k {
            out[i][j] = (0..k).map(|l| tmp[i][l] * inv[l][j]).sum();
        }
    }
    out
}

/// R² of a plain OLS (used by the VIF and Breusch–Pagan auxiliary regressions).
fn aux_r2(y: &[f64], x: &[Vec<f64>]) -> Option<f64> {
    let inv = invert(&xtx(x))?;
    let xty: Vec<f64> = (0..inv.len())
        .map(|j| x.iter().zip(y).map(|(r, yi)| r[j] * yi).sum())
        .collect();
    let b = mat_vec(&inv, &xty);
    let my = mean(y)?;
    let (mut ssr, mut sst) = (0.0, 0.0);
    for (r, yi) in x.iter().zip(y) {
        let f: f64 = r.iter().zip(&b).map(|(a, c)| a * c).sum();
        ssr += (yi - f).powi(2);
        sst += (yi - my).powi(2);
    }
    (sst > 0.0).then(|| 1.0 - ssr / sst)
}

/// Fits `y` on the columns `xs` (each `y.len()` long), with an intercept when `constant`.
/// `names` names the regressors. `None` when the design is singular or too short.
#[must_use]
pub fn ols(
    y: &[f64],
    xs: &[Vec<f64>],
    names: &[String],
    constant: bool,
    cov: CovType,
) -> Option<OlsFit> {
    let n = y.len();
    if xs.iter().any(|c| c.len() != n) || names.len() != xs.len() {
        return None;
    }
    let c = usize::from(constant);
    let k = xs.len() + c;
    if k == 0 || n <= k + 1 {
        return None;
    }
    let x: Vec<Vec<f64>> = (0..n)
        .map(|i| {
            let mut row = Vec::with_capacity(k);
            if constant {
                row.push(1.0);
            }
            row.extend(xs.iter().map(|col| col[i]));
            row
        })
        .collect();
    let inv = invert(&xtx(&x))?;
    let xty: Vec<f64> = (0..k)
        .map(|j| x.iter().zip(y).map(|(r, yi)| r[j] * yi).sum())
        .collect();
    let b = mat_vec(&inv, &xty);
    let fitted: Vec<f64> = x
        .iter()
        .map(|r| r.iter().zip(&b).map(|(a, c)| a * c).sum())
        .collect();
    let resid: Vec<f64> = y.iter().zip(&fitted).map(|(a, f)| a - f).collect();
    let ssr: f64 = resid.iter().map(|e| e * e).sum();
    let my = mean(y)?;
    let sst: f64 = if constant {
        y.iter().map(|v| (v - my).powi(2)).sum()
    } else {
        y.iter().map(|v| v * v).sum()
    };
    let df = n - k;
    let s2 = ssr / df as f64;
    let vcov: Mat = match cov {
        CovType::Classic => inv
            .iter()
            .map(|r| r.iter().map(|v| v * s2).collect())
            .collect(),
        CovType::Hc0 | CovType::Hc1 | CovType::Hc3 => {
            let mut meat = vec![vec![0.0; k]; k];
            for (row, e) in x.iter().zip(&resid) {
                let w = if cov == CovType::Hc3 {
                    let h: f64 = mat_vec(&inv, row).iter().zip(row).map(|(a, b)| a * b).sum();
                    e * e / (1.0 - h).max(1e-12).powi(2)
                } else {
                    e * e
                };
                for i in 0..k {
                    for j in 0..k {
                        meat[i][j] += w * row[i] * row[j];
                    }
                }
            }
            let mut v = sandwich(&inv, &meat);
            if cov == CovType::Hc1 {
                let f = n as f64 / df as f64;
                v.iter_mut().flatten().for_each(|x| *x *= f);
            }
            v
        }
        CovType::Hac(lags) => {
            let mut meat = vec![vec![0.0; k]; k];
            for (row, e) in x.iter().zip(&resid) {
                for i in 0..k {
                    for j in 0..k {
                        meat[i][j] += e * e * row[i] * row[j];
                    }
                }
            }
            for l in 1..=lags.min(n - 1) {
                let w = 1.0 - l as f64 / (lags as f64 + 1.0);
                for t in l..n {
                    let ee = resid[t] * resid[t - l] * w;
                    for i in 0..k {
                        for j in 0..k {
                            meat[i][j] += ee * (x[t][i] * x[t - l][j] + x[t - l][i] * x[t][j]);
                        }
                    }
                }
            }
            sandwich(&inv, &meat)
        }
    };
    let tcrit = t_critical(0.05, df as f64);
    // VIF: each regressor on the others (with an intercept).
    let vif = |j: usize| -> Option<f64> {
        if xs.len() < 2 {
            return None;
        }
        let others: Vec<Vec<f64>> = (0..n)
            .map(|i| {
                let mut r = vec![1.0];
                r.extend(
                    xs.iter()
                        .enumerate()
                        .filter(|(m, _)| *m != j)
                        .map(|(_, col)| col[i]),
                );
                r
            })
            .collect();
        aux_r2(&xs[j], &others).map(|r2| 1.0 / (1.0 - r2).max(1e-12))
    };
    let coefs: Vec<Coef> = b
        .iter()
        .enumerate()
        .map(|(j, &coef)| {
            let se = vcov[j][j].max(0.0).sqrt();
            let se = (se.is_finite() && se > 0.0).then_some(se);
            let t = se.map(|s| coef / s);
            Coef {
                name: if constant && j == 0 {
                    "const".to_owned()
                } else {
                    names[j - c].clone()
                },
                coef,
                se,
                t,
                p: t.and_then(|t| t_two_sided_p(t, df as f64)),
                lo: se.map(|s| coef - tcrit * s),
                hi: se.map(|s| coef + tcrit * s),
                vif: (j >= c).then(|| vif(j - c)).flatten(),
            }
        })
        .collect();
    let r2 = if sst > 0.0 { 1.0 - ssr / sst } else { 0.0 };
    let adj_r2 = 1.0 - (1.0 - r2) * (n - c) as f64 / df as f64;
    let q = k - c;
    let f = (q > 0 && r2 < 1.0).then(|| (r2 / q as f64) / ((1.0 - r2) / df as f64));
    let f_p = f.and_then(|f| f_sf(f, q as f64, df as f64));
    let nf = n as f64;
    let loglik = -nf / 2.0 * ((2.0 * std::f64::consts::PI).ln() + (ssr / nf).ln() + 1.0);
    let dw =
        (ssr > 0.0).then(|| resid.windows(2).map(|w| (w[1] - w[0]).powi(2)).sum::<f64>() / ssr);
    // Breusch–Pagan (Koenker): n·R² of e² on the regressors.
    let (bp, bp_p) = if q > 0 {
        let e2: Vec<f64> = resid.iter().map(|e| e * e).collect();
        let xa: Vec<Vec<f64>> = (0..n)
            .map(|i| {
                let mut r = vec![1.0];
                r.extend(xs.iter().map(|col| col[i]));
                r
            })
            .collect();
        let lm = aux_r2(&e2, &xa).map(|r| r * nf);
        (lm, lm.and_then(|v| chi2_sf(v, q as f64)))
    } else {
        (None, None)
    };
    let (jb, jb_p) = match skew_kurt(&resid) {
        Some((s, ku)) => {
            let jb = nf / 6.0 * (s * s + ku * ku / 4.0);
            (Some(jb), chi2_sf(jb, 2.0))
        }
        None => (None, None),
    };
    // Condition number of the column-scaled design.
    let cond = {
        let norms: Vec<f64> = (0..k)
            .map(|j| x.iter().map(|r| r[j] * r[j]).sum::<f64>().sqrt())
            .collect();
        if norms.iter().all(|v| *v > 0.0) {
            let scaled: Vec<Vec<f64>> = x
                .iter()
                .map(|r| r.iter().zip(&norms).map(|(v, s)| v / s).collect())
                .collect();
            let ev = sym_eigenvalues(&xtx(&scaled));
            let (lo, hi) = ev.iter().fold((f64::INFINITY, 0.0_f64), |(lo, hi), v| {
                (lo.min(*v), hi.max(*v))
            });
            (lo > 0.0).then(|| (hi / lo).sqrt())
        } else {
            None
        }
    };
    Some(OlsFit {
        coefs,
        n,
        k,
        df,
        r2,
        adj_r2,
        f,
        f_p,
        sigma: s2.sqrt(),
        loglik,
        aic: -2.0 * loglik + 2.0 * k as f64,
        bic: -2.0 * loglik + k as f64 * nf.ln(),
        dw,
        bp,
        bp_p,
        jb,
        jb_p,
        cond,
        fitted,
        resid,
    })
}

/// Coefficients of rolling fits over `window` observations; one entry per window end.
#[must_use]
pub fn rolling_ols(
    y: &[f64],
    xs: &[Vec<f64>],
    names: &[String],
    constant: bool,
    window: usize,
) -> Vec<(usize, Vec<f64>)> {
    if window < 3 || y.len() < window {
        return Vec::new();
    }
    (window - 1..y.len())
        .filter_map(|end| {
            let s = end + 1 - window;
            let ys = &y[s..=end];
            let cols: Vec<Vec<f64>> = xs.iter().map(|c| c[s..=end].to_vec()).collect();
            ols(ys, &cols, names, constant, CovType::Classic)
                .map(|f| (end, f.coefs.iter().map(|c| c.coef).collect()))
        })
        .collect()
}

/// Plain-language warnings of a fit.
#[must_use]
pub fn warnings(fit: &OlsFit, cov: CovType, levels: bool) -> Vec<String> {
    let mut out = Vec::new();
    if levels {
        out.push(
            "Regression between price levels: non-stationary series can look related by chance (spurious regression). Prefer returns."
                .to_owned(),
        );
    }
    if fit.coefs.iter().any(|c| c.vif.is_some_and(|v| v > 10.0)) {
        out.push(
            "A VIF above 10: regressors are strongly collinear; coefficients are unstable."
                .to_owned(),
        );
    }
    if cov == CovType::Classic && fit.dw.is_some_and(|d| !(1.5..=2.5).contains(&d)) {
        out.push("Residuals look autocorrelated (Durbin–Watson far from 2) with non-robust errors: use HAC.".to_owned());
    }
    if cov == CovType::Classic && fit.bp_p.is_some_and(|p| p < 0.05) {
        out.push("Breusch–Pagan rejects constant variance: use HC3 or HAC errors.".to_owned());
    }
    out
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;

    #[test]
    fn recovers_known_coefficients() {
        let x1: Vec<f64> = (0..100).map(|i| (i as f64 * 0.37).sin()).collect();
        let x2: Vec<f64> = (0..100).map(|i| (i as f64 * 0.11).cos()).collect();
        let noise: Vec<f64> = (0..100)
            .map(|i| ((i * 13 % 7) as f64 - 3.0) * 0.001)
            .collect();
        let y: Vec<f64> = (0..100)
            .map(|i| 0.5 + 2.0 * x1[i] - 1.0 * x2[i] + noise[i])
            .collect();
        let names = vec!["x1".to_owned(), "x2".to_owned()];
        for cov in [
            CovType::Classic,
            CovType::Hc0,
            CovType::Hc1,
            CovType::Hc3,
            CovType::Hac(4),
        ] {
            let f = ols(&y, &[x1.clone(), x2.clone()], &names, true, cov).unwrap();
            assert!((f.coefs[0].coef - 0.5).abs() < 0.01);
            assert!((f.coefs[1].coef - 2.0).abs() < 0.01);
            assert!((f.coefs[2].coef + 1.0).abs() < 0.01);
            assert!(f.r2 > 0.999);
            assert!(f.coefs[1].p.unwrap() < 1e-6);
            assert!(f.coefs[1].vif.unwrap() >= 1.0);
        }
        let classic = ols(
            &y,
            std::slice::from_ref(&x1),
            &names[..1],
            true,
            CovType::Classic,
        )
        .unwrap();
        assert_eq!(classic.df, 98);
        assert!(classic.f.unwrap() > 0.0 && classic.f_p.unwrap() < 0.05);
        assert!(classic.coefs[1].vif.is_none());
        let roll = rolling_ols(&y, &[x1, x2], &names, true, 30);
        assert_eq!(roll.len(), 71);
    }

    #[test]
    fn singular_design_is_refused() {
        let x: Vec<f64> = (0..20).map(f64::from).collect();
        let y = x.clone();
        let names = vec!["a".to_owned(), "b".to_owned()];
        assert!(ols(&y, &[x.clone(), x], &names, true, CovType::Classic).is_none());
    }
}
