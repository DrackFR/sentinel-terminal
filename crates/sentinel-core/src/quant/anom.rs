//! `ANOM`: abnormal moves of a security's last stored session against its own history:
//! return z-score (σ of the 60 previous sessions), traded value relative to the 20-session
//! average, opening gap and volatility jump (5-session σ over 60-session σ).

use jiff::civil::Date;

use super::math::{mean, sd};
use crate::charts::DayBar;

/// Flag thresholds (the toolbar's Z, RV, GAP and J).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct AnomThresholds {
    pub z: f64,
    pub rel_value: f64,
    /// Fraction (0.02 = 2 %).
    pub gap: f64,
    pub jump: f64,
}

impl Default for AnomThresholds {
    fn default() -> Self {
        Self {
            z: 2.5,
            rel_value: 2.0,
            gap: 0.02,
            jump: 2.0,
        }
    }
}

/// One security's last-session reading.
#[derive(Debug, Clone, PartialEq)]
pub struct AnomRow {
    pub date: Date,
    pub close: f64,
    pub ret: f64,
    pub z: Option<f64>,
    pub rel_value: Option<f64>,
    pub gap: Option<f64>,
    pub jump: Option<f64>,
    /// Names of the crossed thresholds (`Z`, `RV`, `GAP`, `J`).
    pub flags: Vec<&'static str>,
    /// Ranking magnitude: the largest ratio of a reading to its threshold.
    pub score: f64,
}

/// The reading of the last bar of split-neutral `bars` (≥ 62 bars needed).
#[must_use]
pub fn anomaly(bars: &[DayBar], th: &AnomThresholds) -> Option<AnomRow> {
    let n = bars.len();
    if n < 62 {
        return None;
    }
    let rets: Vec<f64> = bars
        .windows(2)
        .map(|w| w[1].close / w[0].close - 1.0)
        .collect();
    let last = *rets.last()?;
    let prev60 = &rets[rets.len() - 61..rets.len() - 1];
    let s60 = sd(prev60).filter(|s| *s > 0.0);
    let z = s60.map(|s| (last - mean(prev60).unwrap_or(0.0)) / s);
    let values: Vec<f64> = bars.iter().map(|b| b.close * b.volume).collect();
    let prev20 = mean(&values[n - 21..n - 1]).filter(|v| *v > 0.0);
    let rel_value = prev20
        .map(|m| values[n - 1] / m)
        .filter(|_| values[n - 1] > 0.0);
    let b = bars[n - 1];
    let gap = (b.open > 0.0 && (b.open - b.close).abs() + (b.high - b.low) > 0.0)
        .then(|| b.open / bars[n - 2].close - 1.0);
    let s5 = sd(&rets[rets.len() - 5..]);
    let jump = s5
        .zip(sd(&rets[rets.len() - 60..]).filter(|s| *s > 0.0))
        .map(|(a, b)| a / b);
    let mut flags = Vec::new();
    let mut score = 0.0_f64;
    let mut check = |name: &'static str, v: Option<f64>, t: f64| {
        if let Some(v) = v {
            score = score.max(v.abs() / t);
            if v.abs() >= t {
                flags.push(name);
            }
        }
    };
    check("Z", z, th.z);
    check("RV", rel_value, th.rel_value);
    check("GAP", gap, th.gap);
    check("J", jump, th.jump);
    Some(AnomRow {
        date: b.date,
        close: b.close,
        ret: last,
        z,
        rel_value,
        gap,
        jump,
        flags,
        score,
    })
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;
    use jiff::ToSpan;

    fn bars(last_move: f64, last_volume: f64) -> Vec<DayBar> {
        let mut d = Date::constant(2025, 1, 1);
        let mut c = 50.0;
        let mut out = Vec::new();
        for i in 0..100 {
            let r = if i == 99 {
                last_move
            } else if i % 2 == 0 {
                0.01
            } else {
                -0.01
            };
            let open = c;
            c *= 1.0 + r;
            out.push(DayBar {
                date: d,
                open,
                high: open.max(c) * 1.001,
                low: open.min(c) * 0.999,
                close: c,
                volume: if i == 99 { last_volume } else { 1_000.0 },
            });
            d = d.checked_add(1.day()).unwrap();
        }
        out
    }

    #[test]
    fn a_big_move_on_heavy_volume_is_flagged() {
        let row = anomaly(&bars(-0.08, 5_000.0), &AnomThresholds::default()).unwrap();
        assert!(row.z.unwrap() < -5.0);
        assert!(row.rel_value.unwrap() > 4.0);
        assert!(row.flags.contains(&"Z") && row.flags.contains(&"RV") && row.flags.contains(&"J"));
        assert!(!row.flags.contains(&"GAP"), "opened at the previous close");
        let quiet = anomaly(&bars(0.01, 1_000.0), &AnomThresholds::default()).unwrap();
        assert!(quiet.flags.is_empty());
        assert!(anomaly(&bars(0.0, 1.0)[..50], &AnomThresholds::default()).is_none());
    }
}
