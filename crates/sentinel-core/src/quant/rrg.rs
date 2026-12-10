//! `RRG`: relative rotation of securities against a benchmark (PersonalBB `rrg.py`).
//!
//! `RS = 100·P/B` on common dates (sampled weekly or daily); `RS-Ratio = 100 + z_w(RS)`
//! and `RS-Momentum = 100 + z_w(ROC of the ratio)`, with trailing `w`-period means and
//! sample standard deviations. Quadrants: Leading (ratio ≥ 100, momentum ≥ 100),
//! Weakening, Lagging, Improving.

use arrow_array::RecordBatch;
use arrow_schema::ArrowError;
use jiff::civil::Date;
use jiff::ToSpan;

use crate::charts::{dates, nums, sample, table, Freq};
use crate::quant::corr::align;
use crate::quant::math::{mean, sd};
use crate::quant::{ints, strs};

/// One rotation point.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RrgPoint {
    pub date: Date,
    pub ratio: f64,
    pub mom: f64,
}

/// Quadrant of a point.
#[must_use]
pub fn quadrant(ratio: f64, mom: f64) -> &'static str {
    match (ratio >= 100.0, mom >= 100.0) {
        (true, true) => "Leading",
        (true, false) => "Weakening",
        (false, false) => "Lagging",
        (false, true) => "Improving",
    }
}

/// One security's rotation.
#[derive(Debug, Clone, PartialEq)]
pub struct RrgSeries {
    /// Every point where both coordinates exist (oldest first).
    pub points: Vec<RrgPoint>,
    pub quadrant: &'static str,
    pub periods_in_quadrant: usize,
    /// Direction of the last move, degrees (0 = right, 90 = up).
    pub heading: Option<f64>,
    pub speed: Option<f64>,
    pub distance: f64,
    pub rel_4w: Option<f64>,
    pub rel_13w: Option<f64>,
    pub rel_52w: Option<f64>,
}

fn zscore(xs: &[Option<f64>], w: usize) -> Vec<Option<f64>> {
    (0..xs.len())
        .map(|i| {
            if i + 1 < w {
                return None;
            }
            let win: Vec<f64> = xs[i + 1 - w..=i].iter().copied().collect::<Option<_>>()?;
            let (m, s) = (mean(&win)?, sd(&win)?);
            let x = xs[i]?;
            (s > 1e-12).then(|| 100.0 + (x - m) / s)
        })
        .collect()
}

/// Return of `s` relative to `b` since the last common date at most `days` before the end.
fn rel(joined: &[(Date, Vec<f64>)], days: i64) -> Option<f64> {
    let last = joined.last()?;
    let cut = last.0.checked_sub(days.days()).ok()?;
    let base = joined.iter().rev().find(|p| p.0 <= cut)?;
    Some((last.1[0] / base.1[0]) / (last.1[1] / base.1[1]) - 1.0)
}

/// The rotation of `asset` against `bench` (`freq` Daily or Weekly, window `w`).
#[must_use]
pub fn rrg(
    asset: &[(Date, f64)],
    bench: &[(Date, f64)],
    freq: Freq,
    w: usize,
) -> Option<RrgSeries> {
    let joined: Vec<(Date, Vec<f64>)> = align(&[asset, bench])
        .into_iter()
        .filter(|p| p.1.iter().all(|v| *v > 0.0))
        .collect();
    let rs_daily: Vec<(Date, f64)> = joined
        .iter()
        .map(|(d, v)| (*d, 100.0 * v[0] / v[1]))
        .collect();
    let rs = sample(&rs_daily, freq);
    let rs_vals: Vec<Option<f64>> = rs.iter().map(|p| Some(p.1)).collect();
    let ratio = zscore(&rs_vals, w);
    let roc: Vec<Option<f64>> = (0..ratio.len())
        .map(|i| {
            let (a, b) = (ratio.get(i.checked_sub(1)?)?.as_ref()?, ratio[i]?);
            Some(100.0 * (b / a - 1.0))
        })
        .collect();
    let mom = zscore(&roc, w);
    let points: Vec<RrgPoint> = (0..rs.len())
        .filter_map(|i| {
            Some(RrgPoint {
                date: rs[i].0,
                ratio: ratio[i]?,
                mom: mom[i]?,
            })
        })
        .collect();
    if points.len() < 2 {
        return None;
    }
    let last = *points.last()?;
    let prev = points[points.len() - 2];
    let q = quadrant(last.ratio, last.mom);
    let periods_in_quadrant = points
        .iter()
        .rev()
        .take_while(|p| quadrant(p.ratio, p.mom) == q)
        .count();
    let (dx, dy) = (last.ratio - prev.ratio, last.mom - prev.mom);
    Some(RrgSeries {
        quadrant: q,
        periods_in_quadrant,
        heading: Some(dy.atan2(dx).to_degrees().rem_euclid(360.0)),
        speed: Some(dx.hypot(dy)),
        distance: (last.ratio - 100.0).hypot(last.mom - 100.0),
        rel_4w: rel(&joined, 28),
        rel_13w: rel(&joined, 91),
        rel_52w: rel(&joined, 365),
        points,
    })
}

/// One row of `rrg.summary`.
#[derive(Debug, Clone, PartialEq)]
pub struct RrgEntry {
    pub key: String,
    pub series: Option<RrgSeries>,
}

/// `rrg.tails`: `key`, `seq` (0 = oldest of the tail), `date`, `ratio`, `mom`.
///
/// # Errors
/// [`ArrowError`] on a schema mismatch (a bug).
pub fn rrg_tails_batch(rows: &[RrgEntry], tail: usize) -> Result<RecordBatch, ArrowError> {
    let pts: Vec<(String, usize, RrgPoint)> = rows
        .iter()
        .filter_map(|e| e.series.as_ref().map(|s| (e.key.clone(), s)))
        .flat_map(|(k, s)| {
            let start = s.points.len().saturating_sub(tail + 1);
            s.points[start..]
                .iter()
                .enumerate()
                .map(move |(i, p)| (k.clone(), i, *p))
                .collect::<Vec<_>>()
        })
        .collect();
    table(vec![
        ("key", strs(&pts, |p| Some(p.0.clone()))),
        ("seq", ints(&pts, |p| Some(p.1 as i64))),
        ("date", dates(&pts, |p| p.2.date)),
        ("ratio", nums(&pts, |p| Some(p.2.ratio))),
        ("mom", nums(&pts, |p| Some(p.2.mom))),
    ])
}

/// `rrg.summary`: `key`, `quadrant`, `ratio`, `mom`, `periods`, `heading`, `speed`,
/// `distance`, `rel_4w`, `rel_13w`, `rel_52w` (empty values when a history is short).
///
/// # Errors
/// [`ArrowError`] on a schema mismatch (a bug).
pub fn rrg_summary_batch(rows: &[RrgEntry]) -> Result<RecordBatch, ArrowError> {
    fn s(e: &RrgEntry) -> Option<&RrgSeries> {
        e.series.as_ref()
    }
    let last = |e: &RrgEntry| s(e).and_then(|x| x.points.last().copied());
    table(vec![
        ("key", strs(rows, |e| Some(e.key.clone()))),
        (
            "quadrant",
            strs(rows, |e| s(e).map(|x| x.quadrant.to_owned())),
        ),
        ("ratio", nums(rows, |e| last(e).map(|p| p.ratio))),
        ("mom", nums(rows, |e| last(e).map(|p| p.mom))),
        (
            "periods",
            ints(rows, |e| s(e).map(|x| x.periods_in_quadrant as i64)),
        ),
        ("heading", nums(rows, |e| s(e).and_then(|x| x.heading))),
        ("speed", nums(rows, |e| s(e).and_then(|x| x.speed))),
        ("distance", nums(rows, |e| s(e).map(|x| x.distance))),
        ("rel_4w", nums(rows, |e| s(e).and_then(|x| x.rel_4w))),
        ("rel_13w", nums(rows, |e| s(e).and_then(|x| x.rel_13w))),
        ("rel_52w", nums(rows, |e| s(e).and_then(|x| x.rel_52w))),
    ])
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;

    fn days(n: usize) -> Vec<Date> {
        let mut d = Date::constant(2023, 1, 2);
        let mut out = Vec::new();
        while out.len() < n {
            if !matches!(
                d.weekday(),
                jiff::civil::Weekday::Saturday | jiff::civil::Weekday::Sunday
            ) {
                out.push(d);
            }
            d = d.checked_add(1.day()).unwrap();
        }
        out
    }

    #[test]
    fn an_accelerating_outperformer_leads() {
        let ds = days(600);
        let bench: Vec<(Date, f64)> = ds
            .iter()
            .enumerate()
            .map(|(i, d)| (*d, 100.0 + (i as f64 * 0.3).sin()))
            .collect();
        // Flat relative strength for most of the history, then accelerating gains.
        let asset: Vec<(Date, f64)> = bench
            .iter()
            .enumerate()
            .map(|(i, (d, b))| {
                let x = i.saturating_sub(500) as f64;
                (
                    *d,
                    b * (1.0 + 0.0002 * x * x / 10.0 + 0.001 * (i as f64 * 0.7).cos()),
                )
            })
            .collect();
        let s = rrg(&asset, &bench, Freq::Weekly, 14).unwrap();
        assert_eq!(s.quadrant, "Leading");
        assert!(s.rel_4w.unwrap() > 0.0);
        let lag = rrg(&bench, &asset, Freq::Weekly, 14).unwrap();
        assert_eq!(lag.quadrant, "Lagging");
        let e = vec![RrgEntry {
            key: "A".into(),
            series: Some(s),
        }];
        assert_eq!(rrg_tails_batch(&e, 8).unwrap().num_rows(), 9);
        assert_eq!(quadrant(101.0, 99.0), "Weakening");
        assert_eq!(quadrant(99.0, 101.0), "Improving");
    }
}
