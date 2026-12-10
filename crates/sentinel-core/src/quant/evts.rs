//! `EVTS`: market-model event study. For each event, α and β of the security on the
//! benchmark over sessions [−250, −30] before day 0; abnormal return = return −
//! (α + β·benchmark return); CARs over [−1,+1], [0,+5], [−5,+20] and a custom window;
//! cross-sectional aggregates (mean, median, t, Patell Z, BMP t, sign test) and the mean
//! CAR path with its ±1.96 s.e. band.

use jiff::civil::Date;

use super::math::{mean, normal_quantile, sd, t_two_sided_p, z_two_sided_p};
use crate::charts::median;

/// Estimation window relative to day 0 (inclusive).
pub const EST_FROM: i64 = -250;
pub const EST_TO: i64 = -30;
/// Fewest estimation returns an event needs.
pub const MIN_EST: usize = 100;
/// Mean-CAR path span (relative sessions; cumulated from `PATH_FROM`).
pub const PATH_FROM: i64 = -10;
pub const PATH_TO: i64 = 20;

/// The fixed CAR windows; the custom one is appended.
pub const WINDOWS: [(i64, i64); 3] = [(-1, 1), (0, 5), (-5, 20)];

/// One event's outcome.
#[derive(Debug, Clone, PartialEq)]
pub struct EventRow {
    /// Index of the security in the caller's list.
    pub security: usize,
    pub event: Date,
    pub day0: Option<Date>,
    /// Why the event is not in the aggregate (`None` when it is).
    pub dropped: Option<&'static str>,
    pub alpha: Option<f64>,
    pub beta: Option<f64>,
    pub sigma: Option<f64>,
    pub n_est: usize,
    /// CAR per window (the three fixed windows, then the custom one).
    pub cars: Vec<Option<f64>>,
    /// Standardised CAR per window (CAR / forecast s.d.).
    pub scars: Vec<Option<f64>>,
    /// Abnormal returns from `PATH_FROM` to `PATH_TO` (None past the data).
    pub path: Vec<Option<f64>>,
}

/// Aggregate of one window.
#[derive(Debug, Clone, PartialEq)]
pub struct WindowAgg {
    pub from: i64,
    pub to: i64,
    pub n: usize,
    pub mean: Option<f64>,
    pub median: Option<f64>,
    pub t: Option<f64>,
    pub t_p: Option<f64>,
    pub patell_z: Option<f64>,
    pub patell_p: Option<f64>,
    pub bmp_t: Option<f64>,
    pub bmp_p: Option<f64>,
    pub positive: Option<f64>,
    pub sign_p: Option<f64>,
}

/// One point of the mean CAR path.
#[derive(Debug, Clone, PartialEq)]
pub struct PathPoint {
    pub rel: i64,
    pub n: usize,
    pub mean_car: Option<f64>,
    pub lo: Option<f64>,
    pub hi: Option<f64>,
}

/// Security returns on the benchmark's sessions: the security's close is carried forward
/// over sessions it did not trade (`traded` false there). Returns `(dates, r_sec, r_mkt,
/// traded)` with returns dated at their second session.
fn on_benchmark(
    sec: &[(Date, f64)],
    mkt: &[(Date, f64)],
) -> (Vec<Date>, Vec<f64>, Vec<f64>, Vec<bool>) {
    let mut j = 0;
    let mut last: Option<f64> = None;
    let mut px: Vec<(Date, Option<f64>, f64, bool)> = Vec::with_capacity(mkt.len());
    for &(d, m) in mkt {
        let mut traded = false;
        while j < sec.len() && sec[j].0 <= d {
            traded = sec[j].0 == d;
            last = Some(sec[j].1);
            j += 1;
        }
        px.push((d, last, m, traded));
    }
    let mut dates = Vec::new();
    let mut rs = Vec::new();
    let mut rm = Vec::new();
    let mut tr = Vec::new();
    for w in px.windows(2) {
        let (Some(a), Some(b)) = (w[0].1, w[1].1) else {
            continue;
        };
        dates.push(w[1].0);
        rs.push(b / a - 1.0);
        rm.push(w[1].2 / w[0].2 - 1.0);
        tr.push(w[1].3);
    }
    (dates, rs, rm, tr)
}

/// Runs the study for one security. `bmo` puts day 0 on the event date itself (release
/// before the open); otherwise day 0 is the next session. Events within `gap` sessions of
/// an earlier kept event are merged into it.
#[must_use]
pub fn study_security(
    security: usize,
    sec: &[(Date, f64)],
    mkt: &[(Date, f64)],
    events: &[Date],
    bmo: bool,
    custom: (i64, i64),
    gap: usize,
) -> Vec<EventRow> {
    let (dates, rs, rm, traded) = on_benchmark(sec, mkt);
    let mut evs = events.to_vec();
    evs.sort();
    evs.dedup();
    let windows: Vec<(i64, i64)> = WINDOWS.iter().copied().chain([custom]).collect();
    let mut last_kept: Option<usize> = None;
    let mut out = Vec::new();
    for ev in evs {
        let idx = dates.partition_point(|d| if bmo { *d < ev } else { *d <= ev });
        let mut row = EventRow {
            security,
            event: ev,
            day0: dates.get(idx).copied(),
            dropped: None,
            alpha: None,
            beta: None,
            sigma: None,
            n_est: 0,
            cars: vec![None; windows.len()],
            scars: vec![None; windows.len()],
            path: Vec::new(),
        };
        if idx >= dates.len() {
            row.dropped = Some("no session after the event");
            out.push(row);
            continue;
        }
        if let Some(k) = last_kept {
            if idx.saturating_sub(k) <= gap {
                row.dropped = Some("merged into an earlier event");
                out.push(row);
                continue;
            }
        }
        if !traded[idx] {
            row.dropped = Some("no trade on day 0");
            out.push(row);
            continue;
        }
        let i0 = idx as i64;
        let (ea, eb) = (i0 + EST_FROM, i0 + EST_TO);
        let est: Vec<usize> = (ea.max(0)..=eb)
            .filter(|i| *i >= 0)
            .map(|i| i as usize)
            .collect();
        row.n_est = est.len();
        if est.len() < MIN_EST {
            row.dropped = Some("fewer than 100 estimation sessions");
            out.push(row);
            continue;
        }
        let ys: Vec<f64> = est.iter().map(|&i| rs[i]).collect();
        let xs: Vec<f64> = est.iter().map(|&i| rm[i]).collect();
        let (mx, my) = (mean(&xs).unwrap_or(0.0), mean(&ys).unwrap_or(0.0));
        let sxx: f64 = xs.iter().map(|x| (x - mx).powi(2)).sum();
        if sxx <= 0.0 {
            row.dropped = Some("benchmark did not move in the estimation window");
            out.push(row);
            continue;
        }
        let beta = xs
            .iter()
            .zip(&ys)
            .map(|(x, y)| (x - mx) * (y - my))
            .sum::<f64>()
            / sxx;
        let alpha = my - beta * mx;
        let ne = est.len() as f64;
        let s2 = xs
            .iter()
            .zip(&ys)
            .map(|(x, y)| (y - alpha - beta * x).powi(2))
            .sum::<f64>()
            / (ne - 2.0);
        let ar = |i: i64| -> Option<f64> {
            usize::try_from(i)
                .ok()
                .filter(|i| *i < rs.len())
                .map(|i| rs[i] - alpha - beta * rm[i])
        };
        for (w, &(a, b)) in windows.iter().enumerate() {
            let span: Vec<i64> = (i0 + a..=i0 + b).collect();
            let ars: Option<Vec<f64>> = span.iter().map(|&i| ar(i)).collect();
            if let Some(ars) = ars {
                let car: f64 = ars.iter().sum();
                let l = span.len() as f64;
                let msum: f64 = span.iter().map(|&i| rm[i as usize]).sum();
                let var = s2 * (l + l * l / ne + (msum - l * mx).powi(2) / sxx);
                row.cars[w] = Some(car);
                row.scars[w] = (var > 0.0).then(|| car / var.sqrt());
            }
        }
        row.path = (PATH_FROM..=PATH_TO).map(|k| ar(i0 + k)).collect();
        row.alpha = Some(alpha);
        row.beta = Some(beta);
        row.sigma = Some(s2.sqrt());
        last_kept = Some(idx);
        out.push(row);
    }
    out
}

/// Cross-sectional aggregates of the kept events, one per window.
#[must_use]
pub fn aggregate(rows: &[EventRow], custom: (i64, i64)) -> (Vec<WindowAgg>, Vec<PathPoint>) {
    let kept: Vec<&EventRow> = rows.iter().filter(|r| r.dropped.is_none()).collect();
    let windows: Vec<(i64, i64)> = WINDOWS.iter().copied().chain([custom]).collect();
    let aggs = windows
        .iter()
        .enumerate()
        .map(|(w, &(from, to))| {
            let cars: Vec<f64> = kept.iter().filter_map(|r| r.cars[w]).collect();
            let scars: Vec<(f64, usize)> = kept
                .iter()
                .filter_map(|r| r.scars[w].map(|s| (s, r.n_est)))
                .collect();
            let n = cars.len();
            let nf = n as f64;
            let m = mean(&cars);
            let s = sd(&cars);
            let t = m
                .zip(s)
                .filter(|(_, s)| *s > 0.0)
                .map(|(m, s)| m / (s / nf.sqrt()));
            let patell_var: f64 = scars
                .iter()
                .map(|(_, ne)| (*ne as f64 - 2.0) / (*ne as f64 - 4.0))
                .sum();
            let patell_z = (!scars.is_empty() && patell_var > 0.0)
                .then(|| scars.iter().map(|p| p.0).sum::<f64>() / patell_var.sqrt());
            let sv: Vec<f64> = scars.iter().map(|p| p.0).collect();
            let bmp_t = mean(&sv)
                .zip(sd(&sv))
                .filter(|(_, s)| *s > 0.0)
                .map(|(m, s)| m / (s / (sv.len() as f64).sqrt()));
            let pos = cars.iter().filter(|c| **c > 0.0).count() as f64;
            let sign_z = (n > 0).then(|| (pos - nf / 2.0) / (nf.sqrt() / 2.0));
            WindowAgg {
                from,
                to,
                n,
                mean: m,
                median: median(&cars),
                t,
                t_p: t.and_then(|t| t_two_sided_p(t, nf - 1.0)),
                patell_z,
                patell_p: patell_z.and_then(z_two_sided_p),
                bmp_t,
                bmp_p: bmp_t.and_then(|t| t_two_sided_p(t, sv.len() as f64 - 1.0)),
                positive: (n > 0).then(|| pos / nf),
                sign_p: sign_z.and_then(z_two_sided_p),
            }
        })
        .collect();
    let z = -normal_quantile(0.025);
    let len = (PATH_TO - PATH_FROM + 1) as usize;
    // Per event, the cumulative AR from PATH_FROM; an event stops at the first missing AR.
    let cum: Vec<Vec<Option<f64>>> = kept
        .iter()
        .map(|r| {
            let mut c = 0.0;
            let mut alive = true;
            (0..len)
                .map(|k| match r.path.get(k).copied().flatten() {
                    Some(a) if alive => {
                        c += a;
                        Some(c)
                    }
                    _ => {
                        alive = false;
                        None
                    }
                })
                .collect()
        })
        .collect();
    let path = (0..len)
        .map(|k| {
            let vals: Vec<f64> = cum.iter().filter_map(|c| c[k]).collect();
            let m = mean(&vals);
            let se = sd(&vals).map(|s| s / (vals.len() as f64).sqrt());
            PathPoint {
                rel: PATH_FROM + k as i64,
                n: vals.len(),
                mean_car: m,
                lo: m.zip(se).map(|(m, s)| m - z * s),
                hi: m.zip(se).map(|(m, s)| m + z * s),
            }
        })
        .collect();
    (aggs, path)
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;
    use jiff::ToSpan;

    fn sessions(n: usize) -> Vec<Date> {
        let mut d = Date::constant(2020, 1, 1);
        (0..n)
            .map(|_| {
                d = d.checked_add(1.day()).unwrap();
                d
            })
            .collect()
    }

    #[test]
    fn a_jump_on_day_zero_is_the_car() {
        let days = sessions(600);
        let rm: Vec<f64> = (0..600)
            .map(|i| ((i * 7 % 13) as f64 - 6.0) / 1_000.0)
            .collect();
        let mut m = 100.0;
        let mut s = 50.0;
        let ev = days[400];
        let mut mkt = Vec::new();
        let mut sec = Vec::new();
        for (i, d) in days.iter().enumerate() {
            m *= 1.0 + rm[i];
            // β = 1.5, α = 0, plus a 5 % jump on the session after the event (AMC).
            let jump = if i == 401 { 0.05 } else { 0.0 };
            s *= 1.0 + 1.5 * rm[i] + jump;
            mkt.push((*d, m));
            sec.push((*d, s));
        }
        let rows = study_security(0, &sec, &mkt, &[ev, days[402]], false, (-2, 10), 5);
        assert_eq!(rows.len(), 2);
        let r = &rows[0];
        assert_eq!(r.day0, Some(days[401]));
        assert!(r.dropped.is_none());
        assert!((r.beta.unwrap() - 1.5).abs() < 1e-6);
        // Compounding inside the jump day makes the AR slightly different from 5 %.
        assert!((r.cars[0].unwrap() - 0.05).abs() < 0.01, "{:?}", r.cars);
        assert_eq!(rows[1].dropped, Some("merged into an earlier event"));
        let (aggs, path) = aggregate(&rows, (-2, 10));
        assert_eq!(aggs.len(), 4);
        assert_eq!(aggs[0].n, 1);
        assert_eq!(path.len(), 31);
        assert!(
            path[9].mean_car.unwrap().abs() < 0.01 && path[10].mean_car.unwrap() > 0.04,
            "day 0 is rel 0"
        );
        // BMO puts day 0 on the event date.
        let bmo = study_security(0, &sec, &mkt, &[ev], true, (-2, 10), 5);
        assert_eq!(bmo[0].day0, Some(ev));
        // Too little history.
        let early = study_security(0, &sec, &mkt, &[days[50]], false, (-2, 10), 5);
        assert_eq!(early[0].dropped, Some("fewer than 100 estimation sessions"));
    }
}
