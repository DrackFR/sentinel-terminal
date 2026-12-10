//! `REGM` / `RMAP`: a Gaussian hidden Markov model of log returns (PersonalBB
//! `regimes.py`). Zero returns are missing observations; returns are clipped at
//! `median ± 10·1.4826·MAD`; a deterministic k-means seeds a scaled Baum–Welch (at most
//! 100 iterations, stop when the log-likelihood gains less than `1e-5·T`), and Viterbi
//! gives the path. States are labelled Bull / Sideways / Bear / Crash by their mean and
//! volatility and returned in that display order.

use jiff::civil::Date;

use crate::charts::{dates, nums, table};
use crate::quant::{ints, strs};
use arrow_array::RecordBatch;
use arrow_schema::ArrowError;

/// Sampling of the closes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RegmFreq {
    Daily,
    Weekly,
}

impl RegmFreq {
    /// Periods per year.
    #[must_use]
    pub fn ppy(self) -> f64 {
        match self {
            Self::Daily => 252.0,
            Self::Weekly => 52.0,
        }
    }
    /// Sessions per period.
    #[must_use]
    pub fn days(self) -> f64 {
        match self {
            Self::Daily => 1.0,
            Self::Weekly => 5.0,
        }
    }
}

/// A fitted HMM (raw state order).
#[derive(Debug, Clone, PartialEq)]
pub struct Hmm {
    pub mu: Vec<f64>,
    pub var: Vec<f64>,
    pub a: Vec<Vec<f64>>,
    pub pi: Vec<f64>,
    pub ll: f64,
    pub iterations: usize,
    pub converged: bool,
    /// Smoothed state probabilities per period.
    pub gamma: Vec<Vec<f64>>,
    /// Viterbi path.
    pub path: Vec<usize>,
}

fn median(v: &mut [f64]) -> f64 {
    v.sort_by(f64::total_cmp);
    let n = v.len();
    if n % 2 == 1 {
        v[n / 2]
    } else {
        0.5 * (v[n / 2 - 1] + v[n / 2])
    }
}

fn pop_mean_var(v: &[f64]) -> (f64, f64) {
    let n = v.len().max(1) as f64;
    let m = v.iter().sum::<f64>() / n;
    (m, v.iter().map(|x| (x - m).powi(2)).sum::<f64>() / n)
}

fn pdf(x: f64, mu: f64, var: f64) -> f64 {
    let z = (x - mu).powi(2) / var;
    ((-0.5 * z).exp() / (2.0 * std::f64::consts::PI * var).sqrt()).max(1e-300)
}

struct EStep {
    gamma: Vec<Vec<f64>>,
    xi: Vec<Vec<f64>>,
    ll: f64,
}

fn emissions(x: &[f64], mask: &[bool], mu: &[f64], var: &[f64]) -> Vec<Vec<f64>> {
    x.iter()
        .zip(mask)
        .map(|(&v, &m)| {
            mu.iter()
                .zip(var)
                .map(|(&u, &s)| if m { pdf(v, u, s) } else { 1.0 })
                .collect()
        })
        .collect()
}

fn e_step(x: &[f64], mask: &[bool], h: &Hmm) -> EStep {
    let (t_len, k) = (x.len(), h.mu.len());
    let b = emissions(x, mask, &h.mu, &h.var);
    let mut alpha = vec![vec![0.0; k]; t_len];
    let mut c = vec![0.0; t_len];
    for t in 0..t_len {
        for j in 0..k {
            let prior = if t == 0 {
                h.pi[j]
            } else {
                (0..k).map(|i| alpha[t - 1][i] * h.a[i][j]).sum()
            };
            alpha[t][j] = prior * b[t][j];
        }
        let s: f64 = alpha[t].iter().sum::<f64>().max(1e-300);
        c[t] = s;
        for v in &mut alpha[t] {
            *v /= s;
        }
    }
    let mut beta = vec![vec![1.0; k]; t_len];
    let mut xi = vec![vec![0.0; k]; k];
    for t in (1..t_len).rev() {
        let w: Vec<f64> = (0..k).map(|j| b[t][j] * beta[t][j] / c[t]).collect();
        for i in 0..k {
            beta[t - 1][i] = (0..k).map(|j| h.a[i][j] * w[j]).sum();
            for j in 0..k {
                xi[i][j] += alpha[t - 1][i] * h.a[i][j] * w[j];
            }
        }
    }
    let gamma: Vec<Vec<f64>> = alpha
        .iter()
        .zip(&beta)
        .map(|(a, bt)| {
            let g: Vec<f64> = a.iter().zip(bt).map(|(x, y)| x * y).collect();
            let s: f64 = g.iter().sum::<f64>().max(1e-300);
            g.iter().map(|v| v / s).collect()
        })
        .collect();
    EStep {
        gamma,
        xi,
        ll: c.iter().map(|v| v.ln()).sum(),
    }
}

fn viterbi(x: &[f64], mask: &[bool], h: &Hmm) -> Vec<usize> {
    let (t_len, k) = (x.len(), h.mu.len());
    if t_len == 0 {
        return Vec::new();
    }
    let b = emissions(x, mask, &h.mu, &h.var);
    let la: Vec<Vec<f64>> =
        h.a.iter()
            .map(|r| r.iter().map(|v| v.max(1e-300).ln()).collect())
            .collect();
    let mut delta: Vec<f64> = (0..k)
        .map(|j| h.pi[j].max(1e-300).ln() + b[0][j].ln())
        .collect();
    let mut back = vec![vec![0usize; k]; t_len];
    for t in 1..t_len {
        let mut next = vec![0.0; k];
        for j in 0..k {
            let (mut best, mut arg) = (f64::NEG_INFINITY, 0);
            for i in 0..k {
                let v = delta[i] + la[i][j];
                if v > best {
                    best = v;
                    arg = i;
                }
            }
            next[j] = best + b[t][j].ln();
            back[t][j] = arg;
        }
        delta = next;
    }
    let mut s = (0..k)
        .max_by(|&i, &j| delta[i].total_cmp(&delta[j]).then(j.cmp(&i)))
        .unwrap_or(0);
    let mut path = vec![0; t_len];
    for t in (0..t_len).rev() {
        path[t] = s;
        s = back[t][s];
    }
    path
}

/// Fits a `k`-state Gaussian HMM to returns `x` (`w` = the k-means feature window).
/// `None` with fewer than `10·k` periods or `10·k` non-zero returns.
#[must_use]
pub fn fit_hmm(x_raw: &[f64], k: usize, w: usize) -> Option<Hmm> {
    let t_len = x_raw.len();
    let mask: Vec<bool> = x_raw.iter().map(|v| *v != 0.0 && v.is_finite()).collect();
    let mut obs: Vec<f64> = x_raw
        .iter()
        .zip(&mask)
        .filter(|(_, m)| **m)
        .map(|(v, _)| *v)
        .collect();
    if k < 2 || t_len < 10 * k || obs.len() < 10 * k {
        return None;
    }
    // Robust clipping.
    let med = median(&mut obs);
    let mut dev: Vec<f64> = obs.iter().map(|v| (v - med).abs()).collect();
    let mad = median(&mut dev);
    let scale = if mad > 0.0 {
        1.4826 * mad
    } else {
        pop_mean_var(&obs).1.sqrt()
    };
    let x: Vec<f64> = x_raw
        .iter()
        .zip(&mask)
        .map(|(&v, &m)| {
            if !m {
                0.0
            } else if scale > 0.0 {
                v.clamp(med - 10.0 * scale, med + 10.0 * scale)
            } else {
                v
            }
        })
        .collect();
    let observed: Vec<f64> = x
        .iter()
        .zip(&mask)
        .filter(|(_, m)| **m)
        .map(|(v, _)| *v)
        .collect();
    let (tot_m, tot_v) = pop_mean_var(&observed);
    let floor = (1e-3 * tot_v).max(1e-14);
    // k-means features: trailing mean and sd, z-standardised.
    let mut f1 = Vec::with_capacity(t_len);
    let mut f2 = Vec::with_capacity(t_len);
    for t in 0..t_len {
        let lo = (t + 1).saturating_sub(w);
        let (m, v) = pop_mean_var(&x[lo..=t]);
        f1.push(m);
        f2.push(v.sqrt());
    }
    let zs = |f: &mut Vec<f64>| {
        let (m, v) = pop_mean_var(f);
        let s = if v > 0.0 { v.sqrt() } else { 1.0 };
        for x in f.iter_mut() {
            *x = (*x - m) / s;
        }
    };
    zs(&mut f1);
    zs(&mut f2);
    let mut order: Vec<usize> = (0..t_len).collect();
    order.sort_by(|&a, &b| f2[a].total_cmp(&f2[b]).then(a.cmp(&b)));
    let mut cent: Vec<(f64, f64)> = (0..k)
        .map(|g| {
            let grp = &order[g * t_len / k..(g + 1) * t_len / k];
            let n = grp.len().max(1) as f64;
            (
                grp.iter().map(|&i| f1[i]).sum::<f64>() / n,
                grp.iter().map(|&i| f2[i]).sum::<f64>() / n,
            )
        })
        .collect();
    let mut labels = vec![usize::MAX; t_len];
    for round in 0..25 {
        let mut changed = false;
        for t in 0..t_len {
            let mut best = (f64::INFINITY, 0);
            for (j, c) in cent.iter().enumerate() {
                let d = (f1[t] - c.0).powi(2) + (f2[t] - c.1).powi(2);
                if d < best.0 {
                    best = (d, j);
                }
            }
            if labels[t] != best.1 {
                labels[t] = best.1;
                changed = true;
            }
        }
        if round > 0 && !changed {
            break;
        }
        for (j, c) in cent.iter_mut().enumerate() {
            let idx: Vec<usize> = (0..t_len).filter(|&t| labels[t] == j).collect();
            if !idx.is_empty() {
                let n = idx.len() as f64;
                *c = (
                    idx.iter().map(|&i| f1[i]).sum::<f64>() / n,
                    idx.iter().map(|&i| f2[i]).sum::<f64>() / n,
                );
            }
        }
    }
    let mut mu = vec![0.0; k];
    let mut var = vec![0.0; k];
    for j in 0..k {
        let pts: Vec<f64> = (0..t_len)
            .filter(|&t| labels[t] == j && mask[t])
            .map(|t| x[t])
            .collect();
        if pts.len() < 2 {
            mu[j] = tot_m + (j as f64 - (k as f64 - 1.0) / 2.0) * tot_v.sqrt() * 0.1;
            var[j] = tot_v.max(floor);
        } else {
            let (m, v) = pop_mean_var(&pts);
            mu[j] = m;
            var[j] = v.max(floor);
        }
    }
    let mut counts = vec![vec![1.0; k]; k];
    for w2 in labels.windows(2) {
        counts[w2[0]][w2[1]] += 1.0;
    }
    let a: Vec<Vec<f64>> = counts
        .iter()
        .map(|r| {
            let s: f64 = r.iter().sum();
            r.iter().map(|v| v / s).collect()
        })
        .collect();
    let mut h = Hmm {
        mu,
        var,
        a,
        pi: vec![1.0 / k as f64; k],
        ll: f64::NEG_INFINITY,
        iterations: 0,
        converged: false,
        gamma: Vec::new(),
        path: Vec::new(),
    };
    let mut prev = f64::NEG_INFINITY;
    for it in 0..100 {
        let e = e_step(&x, &mask, &h);
        if !e.ll.is_finite() {
            return None;
        }
        if it > 0 && e.ll - prev < 1e-5 * t_len as f64 {
            h.converged = true;
            break;
        }
        prev = e.ll;
        h.iterations = it + 1;
        // M step.
        for i in 0..k {
            let s: f64 = e.xi[i].iter().sum();
            if s > 0.0 {
                h.a[i] = e.xi[i].iter().map(|v| v / s).collect();
            }
            let wsum: f64 = (0..t_len).filter(|&t| mask[t]).map(|t| e.gamma[t][i]).sum();
            if wsum >= 1e-9 {
                let m = (0..t_len)
                    .filter(|&t| mask[t])
                    .map(|t| e.gamma[t][i] * x[t])
                    .sum::<f64>()
                    / wsum;
                let v = (0..t_len)
                    .filter(|&t| mask[t])
                    .map(|t| e.gamma[t][i] * (x[t] - m).powi(2))
                    .sum::<f64>()
                    / wsum;
                h.mu[i] = m;
                h.var[i] = v.max(floor);
            }
        }
        let s: f64 = e.gamma[0].iter().sum::<f64>().max(1e-300);
        h.pi = e.gamma[0].iter().map(|v| v / s).collect();
    }
    let e = e_step(&x, &mask, &h);
    h.ll = e.ll;
    h.gamma = e.gamma;
    h.path = viterbi(&x, &mask, &h);
    Some(h)
}

/// A labelled state.
#[derive(Debug, Clone, PartialEq)]
pub struct RegmState {
    /// `alta`, `lateral` (`lateral1`, `lateral2`… when several), `baixa` or `crash`.
    pub key: String,
    /// Bull, Sideways (1, 2…), Bear or Crash.
    pub label: String,
    pub mu_ann: f64,
    pub sigma_ann: f64,
    /// Share of the Viterbi path.
    pub share: f64,
    /// Mean smoothed probability.
    pub share_prob: f64,
    /// `1 / (1 − p_ii)` in sessions.
    pub exp_days: Option<f64>,
    pub segments: usize,
    pub avg_days: Option<f64>,
    /// Segment-length histogram (sessions): 1, 2–5, 6–10, 11–21, 22–63, 64–126, 127+.
    pub durations: [usize; 7],
}

/// A Viterbi segment (display state index; returns of dates `from..=to`).
#[derive(Debug, Clone, PartialEq)]
pub struct Segment {
    pub from: Date,
    pub to: Date,
    pub state: usize,
    pub periods: usize,
    pub ret: f64,
}

/// One period of the path: the close and its state.
#[derive(Debug, Clone, PartialEq)]
pub struct PathRow {
    pub date: Date,
    pub close: f64,
    pub state: usize,
    pub prob: f64,
}

/// The `REGM` answer (states in display order).
#[derive(Debug, Clone, PartialEq)]
pub struct Regm {
    pub states: Vec<RegmState>,
    pub transition: Vec<Vec<f64>>,
    pub transition_counts: Vec<Vec<usize>>,
    /// Smoothed state at the last period and its probabilities.
    pub current: usize,
    pub probs: Vec<f64>,
    pub segments: Vec<Segment>,
    pub path: Vec<PathRow>,
    pub ll: f64,
    pub aic: f64,
    pub bic: f64,
    pub iterations: usize,
    pub converged: bool,
    pub n: usize,
}

impl Regm {
    /// The ongoing Viterbi segment.
    #[must_use]
    pub fn last_segment(&self) -> Option<&Segment> {
        self.segments.last()
    }
}

/// Display order of the raw states: `(raw index, key, label)`.
fn labels(mu: &[f64], var: &[f64]) -> Vec<(usize, String, String)> {
    let k = mu.len();
    let mut rest: Vec<usize> = (0..k).collect();
    let mut crash = None;
    if k >= 3 {
        let hi = (0..k).max_by(|&a, &b| var[a].total_cmp(&var[b]));
        if let Some(h) = hi.filter(|&h| mu[h] < 0.0) {
            crash = Some(h);
            rest.retain(|&i| i != h);
        }
    }
    rest.sort_by(|&a, &b| mu[b].total_cmp(&mu[a]));
    let mut out = Vec::with_capacity(k);
    let n = rest.len();
    for (pos, &i) in rest.iter().enumerate() {
        if pos == 0 {
            out.push((i, "alta".to_owned(), "Bull".to_owned()));
        } else if pos == n - 1 {
            out.push((i, "baixa".to_owned(), "Bear".to_owned()));
        } else if n > 3 {
            out.push((i, format!("lateral{pos}"), format!("Sideways {pos}")));
        } else {
            out.push((i, "lateral".to_owned(), "Sideways".to_owned()));
        }
    }
    // Bear after the sideways states; the loop already orders by μ, so Bear is last of
    // `rest`, then Crash.
    if let Some(c) = crash {
        out.push((c, "crash".to_owned(), "Crash".to_owned()));
    }
    out
}

fn dur_bin(days: f64) -> usize {
    match days {
        d if d <= 1.0 => 0,
        d if d <= 5.0 => 1,
        d if d <= 10.0 => 2,
        d if d <= 21.0 => 3,
        d if d <= 63.0 => 4,
        d if d <= 126.0 => 5,
        _ => 6,
    }
}

/// Minimum returns for a `k`-state fit.
#[must_use]
pub fn min_returns(k: usize, freq: RegmFreq) -> usize {
    match freq {
        RegmFreq::Daily => 30 * k,
        RegmFreq::Weekly => 15 * k,
    }
}

/// `REGM` over closes already sampled at `freq` (positive values only).
#[must_use]
pub fn regm(closes: &[(Date, f64)], k: usize, freq: RegmFreq) -> Option<Regm> {
    let closes: Vec<(Date, f64)> = closes
        .iter()
        .copied()
        .filter(|p| p.1 > 0.0 && p.1.is_finite())
        .collect();
    if closes.len() < 2 {
        return None;
    }
    let x: Vec<f64> = closes.windows(2).map(|w| (w[1].1 / w[0].1).ln()).collect();
    if x.len() < min_returns(k, freq) {
        return None;
    }
    let w = match freq {
        RegmFreq::Daily => 20,
        RegmFreq::Weekly => 8,
    };
    let h = fit_hmm(&x, k, w)?;
    let lab = labels(&h.mu, &h.var);
    let to_disp: Vec<usize> = {
        let mut m = vec![0; k];
        for (d, (raw, _, _)) in lab.iter().enumerate() {
            m[*raw] = d;
        }
        m
    };
    let path: Vec<usize> = h.path.iter().map(|&s| to_disp[s]).collect();
    let t_len = x.len();
    // Segments.
    let mut segments = Vec::new();
    let mut start = 0;
    for t in 1..=t_len {
        if t == t_len || path[t] != path[start] {
            segments.push(Segment {
                from: closes[start + 1].0,
                to: closes[t].0,
                state: path[start],
                periods: t - start,
                ret: closes[t].1 / closes[start].1 - 1.0,
            });
            start = t;
        }
    }
    let mut counts = vec![vec![0usize; k]; k];
    for w2 in path.windows(2) {
        counts[w2[0]][w2[1]] += 1;
    }
    let states: Vec<RegmState> = lab
        .iter()
        .enumerate()
        .map(|(d, (raw, key, label))| {
            let segs: Vec<&Segment> = segments.iter().filter(|s| s.state == d).collect();
            let mut durations = [0usize; 7];
            for s in &segs {
                durations[dur_bin(s.periods as f64 * freq.days())] += 1;
            }
            let pii = h.a[*raw][*raw];
            RegmState {
                key: key.clone(),
                label: label.clone(),
                mu_ann: h.mu[*raw] * freq.ppy(),
                sigma_ann: h.var[*raw].sqrt() * freq.ppy().sqrt(),
                share: path.iter().filter(|&&s| s == d).count() as f64 / t_len as f64,
                share_prob: h.gamma.iter().map(|g| g[*raw]).sum::<f64>() / t_len as f64,
                exp_days: (pii < 1.0).then(|| freq.days() / (1.0 - pii)),
                segments: segs.len(),
                avg_days: (!segs.is_empty()).then(|| {
                    segs.iter().map(|s| s.periods as f64).sum::<f64>() * freq.days()
                        / segs.len() as f64
                }),
                durations,
            }
        })
        .collect();
    let transition: Vec<Vec<f64>> = lab
        .iter()
        .map(|(ri, _, _)| lab.iter().map(|(rj, _, _)| h.a[*ri][*rj]).collect())
        .collect();
    let last_g = h.gamma.last()?;
    let probs: Vec<f64> = lab.iter().map(|(r, _, _)| last_g[*r]).collect();
    let current = (0..k)
        .max_by(|&a, &b| probs[a].total_cmp(&probs[b]))
        .unwrap_or(0);
    let p = (k * k + 2 * k - 1) as f64;
    let n_obs = x.iter().filter(|v| **v != 0.0).count() as f64;
    let path_rows: Vec<PathRow> = (0..t_len)
        .map(|t| PathRow {
            date: closes[t + 1].0,
            close: closes[t + 1].1,
            state: path[t],
            prob: h.gamma[t][lab[path[t]].0],
        })
        .collect();
    Some(Regm {
        states,
        transition,
        transition_counts: counts,
        current,
        probs,
        segments,
        path: path_rows,
        ll: h.ll,
        aic: -2.0 * h.ll + 2.0 * p,
        bic: -2.0 * h.ll + p * n_obs.ln(),
        iterations: h.iterations,
        converged: h.converged,
        n: t_len,
    })
}

/// `regm.path`: `date`, `close`, `state` (display index), `label`, `prob`.
///
/// # Errors
/// [`ArrowError`] on a schema mismatch (a bug).
pub fn regm_path_batch(r: &Regm) -> Result<RecordBatch, ArrowError> {
    let label = |s: usize| r.states.get(s).map(|x| x.label.clone());
    table(vec![
        ("date", dates(&r.path, |p| p.date)),
        ("close", nums(&r.path, |p| Some(p.close))),
        ("state", ints(&r.path, |p| Some(p.state as i64))),
        ("label", strs(&r.path, |p| label(p.state))),
        ("prob", nums(&r.path, |p| Some(p.prob))),
    ])
}

/// `regm.states`: `state`, `key`, `label`, `mu_ann`, `sigma_ann`, `share`, `share_prob`,
/// `exp_days`, `segments`, `avg_days`, `prob_now`, `d1` … `d7`.
///
/// # Errors
/// [`ArrowError`] on a schema mismatch (a bug).
pub fn regm_states_batch(r: &Regm) -> Result<RecordBatch, ArrowError> {
    let idx: Vec<usize> = (0..r.states.len()).collect();
    let st = |i: &usize| &r.states[*i];
    let mut cols = vec![
        ("state", ints(&idx, |i| Some(*i as i64))),
        ("key", strs(&idx, |i| Some(st(i).key.clone()))),
        ("label", strs(&idx, |i| Some(st(i).label.clone()))),
        ("mu_ann", nums(&idx, |i| Some(st(i).mu_ann))),
        ("sigma_ann", nums(&idx, |i| Some(st(i).sigma_ann))),
        ("share", nums(&idx, |i| Some(st(i).share))),
        ("share_prob", nums(&idx, |i| Some(st(i).share_prob))),
        ("exp_days", nums(&idx, |i| st(i).exp_days)),
        ("segments", ints(&idx, |i| Some(st(i).segments as i64))),
        ("avg_days", nums(&idx, |i| st(i).avg_days)),
        ("prob_now", nums(&idx, |i| r.probs.get(*i).copied())),
    ];
    const D: [&str; 7] = ["d1", "d2", "d3", "d4", "d5", "d6", "d7"];
    for (b, name) in D.iter().enumerate() {
        cols.push((name, ints(&idx, move |i| Some(st(i).durations[b] as i64))));
    }
    table(cols)
}

/// `regm.segments`: `from`, `to`, `state`, `label`, `periods`, `ret` (newest first).
///
/// # Errors
/// [`ArrowError`] on a schema mismatch (a bug).
pub fn regm_segments_batch(r: &Regm) -> Result<RecordBatch, ArrowError> {
    let segs: Vec<&Segment> = r.segments.iter().rev().collect();
    let label = |s: usize| r.states.get(s).map(|x| x.label.clone());
    table(vec![
        ("from", dates(&segs, |s| s.from)),
        ("to", dates(&segs, |s| s.to)),
        ("state", ints(&segs, |s| Some(s.state as i64))),
        ("label", strs(&segs, |s| label(s.state))),
        ("periods", ints(&segs, |s| Some(s.periods as i64))),
        ("ret", nums(&segs, |s| Some(s.ret))),
    ])
}

// ------------------------------------------------------------------ RMAP

/// A listing's GARCH volatility state (the `VOLS` kernel) for the regime map.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RmapVol {
    pub state: &'static str,
    /// Annualised σ of the next session.
    pub sigma: f64,
    /// Percentile of σ in its own history (0..=100).
    pub percentile: f64,
    /// Sessions the current state has lasted.
    pub spell: usize,
}

/// The volatility state of `closes` (split-neutral), or `None` on a short history.
#[must_use]
pub fn rmap_vol(closes: &[(Date, f64)]) -> Option<RmapVol> {
    let (rows, sum) = crate::quant::vol::vol_states(closes)?;
    let spell = rows
        .iter()
        .rev()
        .take_while(|r| r.state == sum.current)
        .count();
    Some(RmapVol {
        state: sum.current.label(),
        sigma: sum.sigma_now,
        percentile: sum.percentile,
        spell,
    })
}

/// One `RMAP` listing: its regime fit and volatility state (`None` = too short).
#[derive(Debug, Clone, PartialEq)]
pub struct RmapEntry {
    pub key: String,
    pub regm: Option<Regm>,
    pub vol: Option<RmapVol>,
}

/// `rmap.assets`: `key`, `state`, `regime`, `prob`, `since`, `periods`, `seg_ret`,
/// `mu_ann`, `sigma_ann`, `vol_state`, `vol_sigma`, `vol_pct`, `vol_spell`, `ok`
/// (`regime` is the smoothed state at the last period; `since` and `periods` are the
/// Viterbi segment in progress).
///
/// # Errors
/// [`ArrowError`] on a schema mismatch (a bug).
pub fn rmap_assets_batch(rows: &[RmapEntry]) -> Result<RecordBatch, ArrowError> {
    fn cur(e: &RmapEntry) -> Option<&RegmState> {
        e.regm.as_ref().and_then(|r| r.states.get(r.current))
    }
    fn seg(e: &RmapEntry) -> Option<&Segment> {
        e.regm.as_ref().and_then(Regm::last_segment)
    }
    table(vec![
        ("key", strs(rows, |e| Some(e.key.clone()))),
        (
            "state",
            ints(rows, |e| e.regm.as_ref().map(|r| r.current as i64)),
        ),
        ("regime", strs(rows, |e| cur(e).map(|s| s.label.clone()))),
        (
            "prob",
            nums(rows, |e| {
                e.regm
                    .as_ref()
                    .and_then(|r| r.probs.get(r.current).copied())
            }),
        ),
        ("since", strs(rows, |e| seg(e).map(|s| s.from.to_string()))),
        ("periods", ints(rows, |e| seg(e).map(|s| s.periods as i64))),
        ("seg_ret", nums(rows, |e| seg(e).map(|s| s.ret))),
        ("mu_ann", nums(rows, |e| cur(e).map(|s| s.mu_ann))),
        ("sigma_ann", nums(rows, |e| cur(e).map(|s| s.sigma_ann))),
        (
            "vol_state",
            strs(rows, |e| e.vol.map(|v| v.state.to_owned())),
        ),
        ("vol_sigma", nums(rows, |e| e.vol.map(|v| v.sigma))),
        ("vol_pct", nums(rows, |e| e.vol.map(|v| v.percentile))),
        ("vol_spell", ints(rows, |e| e.vol.map(|v| v.spell as i64))),
        ("ok", ints(rows, |e| Some(i64::from(e.regm.is_some())))),
    ])
}

/// One lane run: consecutive path dates in one state.
struct Run<'a> {
    key: &'a str,
    from: Date,
    to: Date,
    state: usize,
    label: String,
}

/// `rmap.lanes`: `key`, `from`, `to`, `state`, `label`: the Viterbi path from `since`
/// compressed into runs of one state.
///
/// # Errors
/// [`ArrowError`] on a schema mismatch (a bug).
pub fn rmap_lanes_batch(rows: &[RmapEntry], since: Date) -> Result<RecordBatch, ArrowError> {
    let mut runs: Vec<Run<'_>> = Vec::new();
    for e in rows {
        let Some(r) = &e.regm else { continue };
        let start = runs.len();
        for p in r.path.iter().filter(|p| p.date >= since) {
            let open = runs.len() > start;
            match runs.last_mut() {
                Some(last) if open && last.state == p.state => last.to = p.date,
                _ => runs.push(Run {
                    key: &e.key,
                    from: p.date,
                    to: p.date,
                    state: p.state,
                    label: r
                        .states
                        .get(p.state)
                        .map(|s| s.label.clone())
                        .unwrap_or_default(),
                }),
            }
        }
    }
    table(vec![
        ("key", strs(&runs, |r| Some(r.key.to_owned()))),
        ("from", dates(&runs, |r| r.from)),
        ("to", dates(&runs, |r| r.to)),
        ("state", ints(&runs, |r| Some(r.state as i64))),
        ("label", strs(&runs, |r| Some(r.label.clone()))),
    ])
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;
    use crate::quant::test_noise::noise;
    use jiff::ToSpan;

    /// Calm bull spells alternating with violent bear spells.
    fn two_regimes(n: usize) -> Vec<(Date, f64)> {
        let z = noise(n, 7);
        let mut d = Date::constant(2015, 1, 1);
        let mut c = 100.0;
        let mut out = Vec::with_capacity(n);
        for (i, e) in z.iter().enumerate() {
            let bear = (i / 150) % 2 == 1;
            let r = if bear {
                -0.002 + 0.03 * e
            } else {
                0.001 + 0.006 * e
            };
            c *= f64::exp(r);
            d = d.checked_add(1.day()).unwrap();
            out.push((d, c));
        }
        out
    }

    #[test]
    fn hmm_separates_calm_and_violent_spells() {
        let closes = two_regimes(1_200);
        let r = regm(&closes, 2, RegmFreq::Daily).unwrap();
        assert_eq!(r.states.len(), 2);
        assert_eq!(r.states[0].key, "alta");
        assert_eq!(r.states[1].key, "baixa");
        assert!(r.states[1].sigma_ann > 3.0 * r.states[0].sigma_ann);
        // The path follows the true spells most of the time.
        let hits = r
            .path
            .iter()
            .enumerate()
            .filter(|(i, p)| (p.state == 1) == (((i + 1) / 150) % 2 == 1))
            .count();
        assert!(hits as f64 / r.path.len() as f64 > 0.9, "{hits}");
        for row in &r.transition {
            assert!((row.iter().sum::<f64>() - 1.0).abs() < 1e-9);
        }
        assert!((r.probs.iter().sum::<f64>() - 1.0).abs() < 1e-9);
        assert_eq!(
            r.segments.iter().map(|s| s.periods).sum::<usize>(),
            r.path.len()
        );
        assert!(regm_states_batch(&r).unwrap().num_rows() == 2);
    }

    #[test]
    fn four_states_get_a_crash_or_sideways_labels() {
        let closes = two_regimes(1_500);
        let r = regm(&closes, 4, RegmFreq::Daily).unwrap();
        let keys: Vec<&str> = r.states.iter().map(|s| s.key.as_str()).collect();
        assert_eq!(keys[0], "alta");
        assert!(keys.contains(&"baixa"));
        assert_eq!(keys.len(), 4);
        assert!(regm(&closes[..50], 4, RegmFreq::Daily).is_none());
    }
}
