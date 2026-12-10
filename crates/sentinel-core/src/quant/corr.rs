//! `CORR` (pair correlation, beta, rolling correlation, scatter) and `CORM` (pairwise
//! correlation matrix with a hierarchical-clustering order).

use jiff::civil::Date;

use super::math::{mean, pearson, sd, t_two_sided_p};
use crate::charts::{sample, Freq};

/// Inner join of several `(date, value)` series on their common dates (inputs sorted).
#[must_use]
pub fn align(series: &[&[(Date, f64)]]) -> Vec<(Date, Vec<f64>)> {
    let Some(first) = series.first() else {
        return Vec::new();
    };
    let mut idx = vec![0usize; series.len()];
    let mut out = Vec::new();
    'outer: for &(d, v0) in first.iter() {
        let mut row = vec![v0];
        for (k, s) in series.iter().enumerate().skip(1) {
            while idx[k] < s.len() && s[idx[k]].0 < d {
                idx[k] += 1;
            }
            match s.get(idx[k]) {
                Some(&(dk, v)) if dk == d => row.push(v),
                _ => continue 'outer,
            }
        }
        out.push((d, row));
    }
    out
}

/// Default rolling window (periods) of a frequency.
#[must_use]
pub const fn default_window(freq: Freq) -> usize {
    match freq {
        Freq::Daily => 63,
        Freq::Weekly => 26,
        Freq::Monthly => 12,
    }
}

/// One `corr.pair` row: a common sampled date.
#[derive(Debug, Clone, PartialEq)]
pub struct CorrRow {
    pub date: Date,
    pub a_rebased: f64,
    pub b_rebased: f64,
    /// Log returns into this date (none on the first).
    pub ret_a: Option<f64>,
    pub ret_b: Option<f64>,
    pub rolling: Option<f64>,
}

/// Pair statistics of `CORR` (log returns).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct CorrStats {
    pub n: usize,
    pub corr: Option<f64>,
    pub ci_lo: Option<f64>,
    pub ci_hi: Option<f64>,
    pub beta: Option<f64>,
    pub alpha: Option<f64>,
    pub r2: Option<f64>,
    pub t_beta: Option<f64>,
    pub p_beta: Option<f64>,
    /// Correlation of the rebased levels (trending series correlate by construction).
    pub level_corr: Option<f64>,
    pub vol_a: Option<f64>,
    pub vol_b: Option<f64>,
    pub total_a: Option<f64>,
    pub total_b: Option<f64>,
    /// `(1 + total_a) / (1 + total_b) − 1`.
    pub relative: Option<f64>,
}

/// `CORR A B`: closes joined on common dates, sampled at `freq`, log returns.
#[must_use]
pub fn corr_pair(
    a: &[(Date, f64)],
    b: &[(Date, f64)],
    freq: Freq,
    window: usize,
) -> (Vec<CorrRow>, CorrStats) {
    let joined = align(&[a, b]);
    let ca: Vec<(Date, f64)> = joined.iter().map(|(d, v)| (*d, v[0])).collect();
    let cb: Vec<(Date, f64)> = joined.iter().map(|(d, v)| (*d, v[1])).collect();
    let (sa, sb) = (sample(&ca, freq), sample(&cb, freq));
    let mut stats = CorrStats::default();
    if sa.len() < 2 || sa.len() != sb.len() {
        return (Vec::new(), stats);
    }
    let (a0, b0) = (sa[0].1, sb[0].1);
    let ra: Vec<f64> = sa.windows(2).map(|w| (w[1].1 / w[0].1).ln()).collect();
    let rb: Vec<f64> = sb.windows(2).map(|w| (w[1].1 / w[0].1).ln()).collect();
    let window = window.max(5);
    let rows: Vec<CorrRow> = sa
        .iter()
        .zip(&sb)
        .enumerate()
        .map(|(i, (pa, pb))| CorrRow {
            date: pa.0,
            a_rebased: pa.1 / a0 * 100.0,
            b_rebased: pb.1 / b0 * 100.0,
            ret_a: i.checked_sub(1).map(|j| ra[j]),
            ret_b: i.checked_sub(1).map(|j| rb[j]),
            rolling: (i >= window)
                .then(|| pearson(&ra[i - window..i], &rb[i - window..i]))
                .flatten(),
        })
        .collect();
    let n = ra.len();
    stats.n = n;
    let per_year = freq.per_year();
    stats.vol_a = sd(&ra).map(|s| s * per_year.sqrt());
    stats.vol_b = sd(&rb).map(|s| s * per_year.sqrt());
    let last = rows.len() - 1;
    stats.total_a = Some(rows[last].a_rebased / 100.0 - 1.0);
    stats.total_b = Some(rows[last].b_rebased / 100.0 - 1.0);
    stats.relative = Some(rows[last].a_rebased / rows[last].b_rebased - 1.0);
    let la: Vec<f64> = rows.iter().map(|r| r.a_rebased).collect();
    let lb: Vec<f64> = rows.iter().map(|r| r.b_rebased).collect();
    stats.level_corr = pearson(&la, &lb);
    if let Some(rho) = pearson(&ra, &rb) {
        stats.corr = Some(rho);
        stats.r2 = Some(rho * rho);
        if n > 3 {
            let z = rho.clamp(-0.999_999_999, 0.999_999_999).atanh();
            let se = 1.0 / ((n - 3) as f64).sqrt();
            stats.ci_lo = Some((z - 1.96 * se).tanh());
            stats.ci_hi = Some((z + 1.96 * se).tanh());
        }
        if let (Some(sa_), Some(sb_), Some(ma), Some(mb)) = (sd(&ra), sd(&rb), mean(&ra), mean(&rb))
        {
            let beta = rho * sa_ / sb_;
            stats.beta = Some(beta);
            stats.alpha = Some(ma - beta * mb);
            if rho.abs() < 1.0 && n > 2 {
                let t = rho * ((n - 2) as f64 / (1.0 - rho * rho)).sqrt();
                stats.t_beta = Some(t);
                stats.p_beta = t_two_sided_p(t, (n - 2) as f64);
            }
        }
    }
    (rows, stats)
}

/// The `CORR`/`CORM` matrix: Pearson correlation of simple returns of each pair on the
/// dates both have (closes sampled at `freq` after the join), with the observation count.
#[must_use]
pub fn corr_matrix(
    series: &[Vec<(Date, f64)>],
    freq: Freq,
) -> (Vec<Vec<Option<f64>>>, Vec<Vec<usize>>) {
    let n = series.len();
    let mut m = vec![vec![None; n]; n];
    let mut obs = vec![vec![0usize; n]; n];
    for i in 0..n {
        let own = sample(&series[i], freq);
        obs[i][i] = own.len().saturating_sub(1);
        m[i][i] = (obs[i][i] >= 3).then_some(1.0);
        for j in i + 1..n {
            let joined = align(&[&series[i], &series[j]]);
            let ca: Vec<(Date, f64)> = joined.iter().map(|(d, v)| (*d, v[0])).collect();
            let cb: Vec<(Date, f64)> = joined.iter().map(|(d, v)| (*d, v[1])).collect();
            let (sa, sb) = (sample(&ca, freq), sample(&cb, freq));
            let ra: Vec<f64> = sa.windows(2).map(|w| w[1].1 / w[0].1 - 1.0).collect();
            let rb: Vec<f64> = sb.windows(2).map(|w| w[1].1 / w[0].1 - 1.0).collect();
            let rho = pearson(&ra, &rb);
            m[i][j] = rho;
            m[j][i] = rho;
            obs[i][j] = ra.len();
            obs[j][i] = ra.len();
        }
    }
    (m, obs)
}

/// Linkage of the `CORM` clustering.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Linkage {
    Average,
    Single,
    Complete,
}

/// One merge of the dendrogram: node ids `< n` are leaves, `n + k` the k-th merge.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Merge {
    pub left: usize,
    pub right: usize,
    pub height: f64,
    pub size: usize,
}

/// Agglomerative clustering on the distance `√(½(1 − ρ))` (a missing ρ counts as 0).
/// Returns the leaf order of the dendrogram and its merges.
#[must_use]
pub fn cluster(matrix: &[Vec<Option<f64>>], linkage: Linkage) -> (Vec<usize>, Vec<Merge>) {
    let n = matrix.len();
    if n == 0 {
        return (Vec::new(), Vec::new());
    }
    let dist = |i: usize, j: usize| -> f64 {
        let rho = if i == j { Some(1.0) } else { matrix[i][j] };
        (0.5 * (1.0 - rho.unwrap_or(0.0))).max(0.0).sqrt()
    };
    // Active clusters: (node id, members).
    let mut active: Vec<(usize, Vec<usize>)> = (0..n).map(|i| (i, vec![i])).collect();
    let mut merges = Vec::new();
    let mut children: Vec<(usize, usize)> = Vec::new();
    while active.len() > 1 {
        let mut best = (0usize, 1usize, f64::INFINITY);
        for x in 0..active.len() {
            for y in x + 1..active.len() {
                let ds = active[x]
                    .1
                    .iter()
                    .flat_map(|&i| active[y].1.iter().map(move |&j| (i, j)))
                    .map(|(i, j)| dist(i, j));
                let d = match linkage {
                    Linkage::Single => ds.fold(f64::INFINITY, f64::min),
                    Linkage::Complete => ds.fold(0.0, f64::max),
                    Linkage::Average => {
                        let (s, c) = ds.fold((0.0, 0usize), |(s, c), d| (s + d, c + 1));
                        s / c.max(1) as f64
                    }
                };
                if d < best.2 {
                    best = (x, y, d);
                }
            }
        }
        let (x, y, h) = best;
        let (id_y, mem_y) = active.remove(y);
        let (id_x, mut mem_x) = active.remove(x);
        mem_x.extend(mem_y);
        let id = n + merges.len();
        merges.push(Merge {
            left: id_x,
            right: id_y,
            height: h,
            size: mem_x.len(),
        });
        children.push((id_x, id_y));
        active.push((id, mem_x));
    }
    // Leaf order: depth-first, left before right.
    let mut order = Vec::with_capacity(n);
    let mut stack = vec![active.first().map_or(0, |a| a.0)];
    while let Some(node) = stack.pop() {
        if node < n {
            order.push(node);
        } else if let Some(&(l, r)) = children.get(node - n) {
            stack.push(r);
            stack.push(l);
        }
    }
    (order, merges)
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;
    use jiff::ToSpan;

    fn series(start: f64, rets: &[f64]) -> Vec<(Date, f64)> {
        let mut d = Date::constant(2024, 1, 1);
        let mut c = start;
        let mut out = vec![(d, c)];
        for r in rets {
            d = d.checked_add(1.day()).unwrap();
            c *= 1.0 + r;
            out.push((d, c));
        }
        out
    }

    #[test]
    fn pair_beta_of_a_scaled_series_is_the_scale() {
        let rb: Vec<f64> = (0..200)
            .map(|i| ((i * 7 % 11) as f64 - 5.0) / 500.0)
            .collect();
        let ra: Vec<f64> = rb.iter().map(|r| ((1.0 + r).powf(2.0)) - 1.0).collect();
        let (rows, st) = corr_pair(&series(10.0, &ra), &series(20.0, &rb), Freq::Daily, 20);
        assert_eq!(rows.len(), 201);
        assert!((st.corr.unwrap() - 1.0).abs() < 1e-9);
        assert!(
            (st.beta.unwrap() - 2.0).abs() < 1e-9,
            "log returns scale exactly"
        );
        assert!(rows[19].rolling.is_none() && rows[20].rolling.is_some());
        assert!(st.ci_lo.unwrap() <= st.corr.unwrap());
    }

    #[test]
    fn clustering_groups_correlated_blocks() {
        let m = vec![
            vec![Some(1.0), Some(0.9), Some(0.1), Some(0.0)],
            vec![Some(0.9), Some(1.0), Some(0.0), Some(0.1)],
            vec![Some(0.1), Some(0.0), Some(1.0), Some(0.8)],
            vec![Some(0.0), Some(0.1), Some(0.8), Some(1.0)],
        ];
        for link in [Linkage::Average, Linkage::Single, Linkage::Complete] {
            let (order, merges) = cluster(&m, link);
            assert_eq!(merges.len(), 3);
            let pos = |x: usize| order.iter().position(|&o| o == x).unwrap();
            assert_eq!(pos(0).abs_diff(pos(1)), 1);
            assert_eq!(pos(2).abs_diff(pos(3)), 1);
            assert!(merges[0].height < merges[2].height);
        }
    }

    #[test]
    fn align_keeps_common_dates_only() {
        let a = series(1.0, &[0.0; 5]);
        let b: Vec<(Date, f64)> = a.iter().step_by(2).copied().collect();
        assert_eq!(align(&[&a, &b]).len(), 3);
    }
}
