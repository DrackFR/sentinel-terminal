//! `HYPO`: tests a trading hypothesis as an event study (PersonalBB `hypo.py`).
//!
//! Signal days are the days where every condition (ANDed, on the subject or on another
//! listing read on the same date) holds. For each horizon `h` the forward returns of the
//! signal days (optionally non-overlapping) are compared with the other evaluable days:
//! one-sample t, Welch t, Cohen's d, a bootstrap p against the pool and a Bonferroni flag;
//! the same statistics on each side of an in/out-of-sample split; and an equity curve of
//! trading the signal against buy and hold.
//!
//! Condition grammar (one token, `@<key>` = on another listing):
//! `ret:N:OP:V` (N-day return in %), `gap:OP:V` (open vs previous close in %),
//! `ma:N:above|below`, `rsi:N:OP:V`, `vol:calm,transition,stress` (full-sample GARCH
//! state), `regime:K:alta,lateral,baixa,crash` (full-sample HMM path), `dow:1,5`,
//! `month:12`. OP is one of `>=`, `<=`, `>`, `<`.

use std::collections::HashMap;

use arrow_array::RecordBatch;
use arrow_schema::ArrowError;
use jiff::civil::Date;

use crate::charts::{dates, nums, table, DayBar};
use crate::quant::ints;
use crate::quant::math::{mean, sd, t_two_sided_p};
use crate::quant::regm::{regm, RegmFreq};
use crate::quant::tscr::rsi;
use crate::quant::vol::vol_states;

/// A comparison.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Op {
    Ge,
    Le,
    Gt,
    Lt,
}

impl Op {
    fn parse(s: &str) -> Result<Self, String> {
        Ok(match s.trim() {
            ">=" | "≥" => Self::Ge,
            "<=" | "≤" => Self::Le,
            ">" => Self::Gt,
            "<" => Self::Lt,
            _ => return Err(format!("operator {s}")),
        })
    }
    fn test(self, a: f64, b: f64) -> bool {
        match self {
            Self::Ge => a >= b,
            Self::Le => a <= b,
            Self::Gt => a > b,
            Self::Lt => a < b,
        }
    }
    fn text(self) -> &'static str {
        match self {
            Self::Ge => "≥",
            Self::Le => "≤",
            Self::Gt => ">",
            Self::Lt => "<",
        }
    }
}

/// A condition type.
#[derive(Debug, Clone, PartialEq)]
pub enum CondKind {
    Ret { n: usize, op: Op, value: f64 },
    Gap { op: Op, value: f64 },
    Ma { n: usize, above: bool },
    Rsi { n: usize, op: Op, value: f64 },
    Vol { states: Vec<String> },
    Regime { k: usize, states: Vec<String> },
    Dow { days: Vec<i8> },
    Month { months: Vec<i8> },
}

/// A condition, on the subject (`on = None`) or another listing.
#[derive(Debug, Clone, PartialEq)]
pub struct HypoCond {
    pub kind: CondKind,
    pub on: Option<String>,
}

fn int(
    s: Option<&&str>,
    lo: usize,
    hi: usize,
    def: Option<usize>,
    what: &str,
) -> Result<usize, String> {
    match s.map(|x| x.trim()).filter(|x| !x.is_empty()) {
        None => def.ok_or_else(|| format!("{what} is required")),
        Some(x) => x
            .parse::<usize>()
            .ok()
            .filter(|v| (lo..=hi).contains(v))
            .ok_or_else(|| format!("{what} {lo}..{hi}")),
    }
}

fn val(s: Option<&&str>, what: &str) -> Result<f64, String> {
    s.and_then(|x| x.trim().parse::<f64>().ok())
        .filter(|v| v.is_finite())
        .ok_or_else(|| format!("{what} needs a number"))
}

fn list(s: Option<&&str>) -> Vec<String> {
    s.map(|x| {
        x.split(',')
            .map(|v| v.trim().to_ascii_lowercase())
            .filter(|v| !v.is_empty())
            .collect()
    })
    .unwrap_or_default()
}

impl HypoCond {
    /// Parses one condition token.
    ///
    /// # Errors
    /// A message naming the bad part.
    pub fn parse(token: &str) -> Result<Self, String> {
        let (body, on) = match token.split_once('@') {
            Some((b, o)) if !o.trim().is_empty() => (b, Some(o.trim().to_owned())),
            Some((b, _)) => (b, None),
            None => (token, None),
        };
        let p: Vec<&str> = body.split(':').collect();
        let kind = match p[0].trim().to_ascii_lowercase().as_str() {
            "ret" => CondKind::Ret {
                n: int(p.get(1), 1, 252, Some(1), "n")?,
                op: Op::parse(p.get(2).copied().unwrap_or(""))?,
                value: val(p.get(3), "ret")?,
            },
            "gap" => CondKind::Gap {
                op: Op::parse(p.get(1).copied().unwrap_or(""))?,
                value: val(p.get(2), "gap")?,
            },
            "ma" => CondKind::Ma {
                n: int(p.get(1), 2, 400, None, "n")?,
                above: match p.get(2).map(|s| s.trim().to_ascii_lowercase()).as_deref() {
                    Some("above" | ">" | ">=") => true,
                    Some("below" | "<" | "<=") => false,
                    _ => return Err("ma needs above or below".into()),
                },
            },
            "rsi" => {
                let value = val(p.get(3), "rsi")?;
                if !(0.0..=100.0).contains(&value) {
                    return Err("rsi level 0..100".into());
                }
                CondKind::Rsi {
                    n: int(p.get(1), 2, 100, Some(14), "n")?,
                    op: Op::parse(p.get(2).copied().unwrap_or(""))?,
                    value,
                }
            }
            "vol" => {
                let states = list(p.get(1));
                if states.is_empty()
                    || states
                        .iter()
                        .any(|s| !["calm", "transition", "stress"].contains(&s.as_str()))
                {
                    return Err("vol states: calm, transition, stress".into());
                }
                CondKind::Vol { states }
            }
            "regime" => {
                let states = list(p.get(2));
                if states.is_empty()
                    || states
                        .iter()
                        .any(|s| !["alta", "lateral", "baixa", "crash"].contains(&s.as_str()))
                {
                    return Err("regime states: alta, lateral, baixa, crash".into());
                }
                CondKind::Regime {
                    k: int(p.get(1), 2, 5, Some(4), "k")?,
                    states,
                }
            }
            "dow" => {
                let days: Vec<i8> = list(p.get(1))
                    .iter()
                    .filter_map(|d| d.parse().ok())
                    .filter(|d| (1..=5).contains(d))
                    .collect();
                if days.is_empty() {
                    return Err("dow days 1..5".into());
                }
                CondKind::Dow { days }
            }
            "month" => {
                let months: Vec<i8> = list(p.get(1))
                    .iter()
                    .filter_map(|d| d.parse().ok())
                    .filter(|d| (1..=12).contains(d))
                    .collect();
                if months.is_empty() {
                    return Err("months 1..12".into());
                }
                CondKind::Month { months }
            }
            other => return Err(format!("unknown condition {other}")),
        };
        Ok(Self { kind, on })
    }

    /// The condition in words.
    #[must_use]
    pub fn text(&self) -> String {
        let s = match &self.kind {
            CondKind::Ret { n, op, value } => format!("{n}-day return {} {value}%", op.text()),
            CondKind::Gap { op, value } => format!("gap {} {value}%", op.text()),
            CondKind::Ma { n, above } => {
                format!("close {} SMA{n}", if *above { "above" } else { "below" })
            }
            CondKind::Rsi { n, op, value } => format!("RSI{n} {} {value}", op.text()),
            CondKind::Vol { states } => format!("vol state in {}", states.join("/")),
            CondKind::Regime { k, states } => format!("K{k} regime in {}", states.join("/")),
            CondKind::Dow { days } => format!("weekday in {days:?}"),
            CondKind::Month { months } => format!("month in {months:?}"),
        };
        match &self.on {
            Some(o) => format!("{s} on {o}"),
            None => s,
        }
    }
}

/// The in/out-of-sample split.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Split {
    Share(f64),
    Date(Date),
}

/// A hypothesis.
#[derive(Debug, Clone, PartialEq)]
pub struct HypoSpec {
    pub conds: Vec<HypoCond>,
    pub horizons: Vec<usize>,
    pub non_overlapping: bool,
    /// Enter at the next close instead of the signal close.
    pub next: bool,
    pub split: Split,
    pub short: bool,
    /// Round-trip cost as a fraction.
    pub cost: f64,
}

/// Descriptive statistics of a sample (percent returns).
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Describe {
    pub n: usize,
    pub mean: Option<f64>,
    pub median: Option<f64>,
    pub sd: Option<f64>,
    pub hit: Option<f64>,
    pub p05: Option<f64>,
    pub p95: Option<f64>,
}

fn quant(sorted: &[f64], q: f64) -> Option<f64> {
    if sorted.is_empty() {
        return None;
    }
    let pos = q * (sorted.len() - 1) as f64;
    let lo = pos.floor() as usize;
    let hi = pos.ceil() as usize;
    Some(sorted[lo] + (sorted[hi] - sorted[lo]) * (pos - lo as f64))
}

fn describe(x: &[f64]) -> Describe {
    let mut s = x.to_vec();
    s.sort_by(f64::total_cmp);
    Describe {
        n: x.len(),
        mean: mean(x),
        median: quant(&s, 0.5),
        sd: sd(x),
        hit: (!x.is_empty())
            .then(|| x.iter().filter(|v| **v > 0.0).count() as f64 / x.len() as f64),
        p05: quant(&s, 0.05),
        p95: quant(&s, 0.95),
    }
}

/// Comparison of the events with the rest at one horizon.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Compare {
    pub ev: Describe,
    pub rest: Describe,
    pub pool_mean: Option<f64>,
    pub pool_hit: Option<f64>,
    pub t: Option<f64>,
    pub p: Option<f64>,
    pub welch_t: Option<f64>,
    pub welch_p: Option<f64>,
    pub d: Option<f64>,
    pub excess: Option<f64>,
}

fn compare(ev: &[f64], rest: &[f64], pool: &[f64]) -> Compare {
    let (e, r) = (describe(ev), describe(rest));
    let t = e
        .mean
        .zip(e.sd)
        .and_then(|(m, s)| (s > 0.0).then(|| m / (s / (ev.len() as f64).sqrt())));
    let (welch_t, welch_p) = match (e.mean, e.sd, r.mean, r.sd) {
        (Some(ma), Some(sa), Some(mb), Some(sb)) => {
            let (na, nb) = (ev.len() as f64, rest.len() as f64);
            let (va, vb) = (sa * sa / na, sb * sb / nb);
            let se2 = va + vb;
            if se2 > 0.0 {
                let df = se2 * se2 / (va * va / (na - 1.0) + vb * vb / (nb - 1.0));
                let tt = (ma - mb) / se2.sqrt();
                (Some(tt), t_two_sided_p(tt, df))
            } else {
                (None, None)
            }
        }
        _ => (None, None),
    };
    let d = match (e.mean, r.mean) {
        (Some(ma), Some(mb)) if ev.len() + rest.len() > 2 => {
            let ss: f64 = ev.iter().map(|x| (x - ma).powi(2)).sum::<f64>()
                + rest.iter().map(|x| (x - mb).powi(2)).sum::<f64>();
            let s = (ss / (ev.len() + rest.len() - 2) as f64).sqrt();
            (s > 0.0).then(|| (ma - mb) / s)
        }
        _ => None,
    };
    let pm = mean(pool);
    Compare {
        ev: e,
        rest: r,
        pool_mean: pm,
        pool_hit: describe(pool).hit,
        t,
        p: t.and_then(|t| t_two_sided_p(t, ev.len() as f64 - 1.0)),
        welch_t,
        welch_p,
        d,
        excess: e.mean.zip(pm).map(|(a, b)| a - b),
    }
}

/// One horizon of the answer.
#[derive(Debug, Clone, PartialEq)]
pub struct HorizonRow {
    pub h: usize,
    pub all: Compare,
    pub boot_p: Option<f64>,
    pub boot_lo: Option<f64>,
    pub boot_hi: Option<f64>,
    pub bonferroni: bool,
    pub ins: Compare,
    pub oos: Compare,
}

/// One signal day.
#[derive(Debug, Clone, PartialEq)]
pub struct EventRow {
    pub date: Date,
    /// Forward return (%) and whether it was used, per horizon.
    pub fwd: Vec<(Option<f64>, bool)>,
}

/// One equity point.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct EquityRow {
    pub date: Date,
    pub equity: f64,
    pub hold: f64,
}

/// Trading statistics of one horizon.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct TradeStats {
    pub trades: usize,
    pub win_rate: Option<f64>,
    pub avg: Option<f64>,
    pub total: Option<f64>,
    pub cagr: Option<f64>,
    pub max_dd: Option<f64>,
    pub exposure: Option<f64>,
    pub bh_total: Option<f64>,
    pub bh_cagr: Option<f64>,
    pub bh_max_dd: Option<f64>,
}

/// The `HYPO` answer.
#[derive(Debug, Clone, PartialEq)]
pub struct Hypo {
    pub horizons: Vec<HorizonRow>,
    pub events: Vec<EventRow>,
    pub split_date: Option<Date>,
    pub evaluable: usize,
    pub signals: usize,
    pub active_now: Option<bool>,
    pub last_date: Date,
    pub caveats: Vec<String>,
}

fn split_mix(s: &mut u64) -> u64 {
    *s = s.wrapping_add(0x9E37_79B9_7F4A_7C15);
    let mut z = *s;
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^ (z >> 31)
}

fn bootstrap(
    pool: &[f64],
    n: usize,
    obs: f64,
    seed: u64,
) -> (Option<f64>, Option<f64>, Option<f64>) {
    if pool.is_empty() || n == 0 {
        return (None, None, None);
    }
    let mu = pool.iter().sum::<f64>() / pool.len() as f64;
    let b = (1_500_000 / n).clamp(200, 2000);
    let mut s = seed;
    let mut means = Vec::with_capacity(b);
    let mut extreme = 0usize;
    for _ in 0..b {
        let m = (0..n)
            .map(|_| pool[(split_mix(&mut s) % pool.len() as u64) as usize])
            .sum::<f64>()
            / n as f64;
        if (m - mu).abs() >= (obs - mu).abs() - 1e-15 {
            extreme += 1;
        }
        means.push(m);
    }
    means.sort_by(f64::total_cmp);
    (
        Some((1 + extreme) as f64 / (b + 1) as f64),
        quant(&means, 0.025),
        quant(&means, 0.975),
    )
}

/// Per-day condition values of `bars` (None = not evaluable).
fn cond_values(c: &CondKind, bars: &[DayBar]) -> Vec<Option<bool>> {
    let n = bars.len();
    let close: Vec<f64> = bars.iter().map(|b| b.close).collect();
    match c {
        CondKind::Ret { n: k, op, value } => (0..n)
            .map(|i| {
                let p = close[i.checked_sub(*k)?];
                (p > 0.0).then(|| op.test((close[i] / p - 1.0) * 100.0, *value))
            })
            .collect(),
        CondKind::Gap { op, value } => (0..n)
            .map(|i| {
                let p = close[i.checked_sub(1)?];
                (p > 0.0 && bars[i].open > 0.0)
                    .then(|| op.test((bars[i].open / p - 1.0) * 100.0, *value))
            })
            .collect(),
        CondKind::Ma { n: k, above } => {
            let m = crate::quant::tscr::sma(&close, *k);
            (0..n)
                .map(|i| {
                    let d = close[i] / m[i]? - 1.0;
                    Some(if *above { d > 0.0 } else { d < 0.0 })
                })
                .collect()
        }
        CondKind::Rsi { n: k, op, value } => rsi(&close, *k)
            .into_iter()
            .map(|r| r.map(|r| op.test(r, *value)))
            .collect(),
        CondKind::Vol { states } => {
            let mut out = vec![None; n];
            let cl: Vec<(Date, f64)> = bars.iter().map(|b| (b.date, b.close)).collect();
            if let Some((rows, _)) = vol_states(&cl) {
                for (i, r) in rows.iter().enumerate() {
                    out[i + 1] = Some(
                        states
                            .iter()
                            .any(|s| s == &r.state.label().to_ascii_lowercase()),
                    );
                }
            }
            out
        }
        CondKind::Regime { k, states } => {
            let mut out = vec![None; n];
            let cl: Vec<(Date, f64)> = bars.iter().map(|b| (b.date, b.close)).collect();
            if let Some(r) = regm(&cl, *k, RegmFreq::Daily) {
                let pos: HashMap<Date, usize> =
                    bars.iter().enumerate().map(|(i, b)| (b.date, i)).collect();
                for p in &r.path {
                    if let Some(&i) = pos.get(&p.date) {
                        let key = &r.states[p.state].key;
                        out[i] = Some(states.iter().any(|s| key.starts_with(s.as_str())));
                    }
                }
            }
            out
        }
        CondKind::Dow { days } => bars
            .iter()
            .map(|b| Some(days.contains(&b.date.weekday().to_monday_one_offset())))
            .collect(),
        CondKind::Month { months } => bars
            .iter()
            .map(|b| Some(months.contains(&b.date.month())))
            .collect(),
    }
}

/// Runs `spec` on the subject `bars` (others: listings named by the conditions).
#[must_use]
pub fn run(
    spec: &HypoSpec,
    bars: &[DayBar],
    others: &HashMap<String, Vec<DayBar>>,
) -> Option<Hypo> {
    let n = bars.len();
    if n < 30 || spec.conds.is_empty() || spec.horizons.is_empty() {
        return None;
    }
    let close: Vec<f64> = bars.iter().map(|b| b.close).collect();
    // Per condition, per subject day.
    let mut vals: Vec<Vec<Option<bool>>> = Vec::with_capacity(spec.conds.len());
    let mut caveats = Vec::new();
    for c in &spec.conds {
        match &c.on {
            None => vals.push(cond_values(&c.kind, bars)),
            Some(o) => {
                let ob = others.get(o)?;
                let v = cond_values(&c.kind, ob);
                let at: HashMap<Date, Option<bool>> =
                    ob.iter().zip(v).map(|(b, x)| (b.date, x)).collect();
                vals.push(
                    bars.iter()
                        .map(|b| at.get(&b.date).copied().flatten())
                        .collect(),
                );
                if !spec.next {
                    caveats.push(format!("{} is read on the same date as the entry close", o));
                }
            }
        }
        if matches!(c.kind, CondKind::Vol { .. } | CondKind::Regime { .. }) {
            caveats.push("vol / regime states are fitted on the full sample (in-sample)".into());
        }
    }
    let evaluable: Vec<bool> = (0..n)
        .map(|i| vals.iter().all(|v| v[i].is_some()))
        .collect();
    let signal: Vec<bool> = (0..n)
        .map(|i| evaluable[i] && vals.iter().all(|v| v[i] == Some(true)))
        .collect();
    let univ: Vec<usize> = (0..n).filter(|&i| evaluable[i]).collect();
    if univ.is_empty() {
        return None;
    }
    let split_date = match spec.split {
        Split::Share(s) => bars[univ[((univ.len() as f64 * s) as usize).min(univ.len() - 1)]].date,
        Split::Date(d) => d,
    };
    let lag = usize::from(spec.next);
    let sgn = if spec.short { -1.0 } else { 1.0 };
    let fwd = |i: usize, h: usize| -> Option<f64> {
        let e = close.get(i + lag)?;
        let x = close.get(i + lag + h)?;
        Some(sgn * (x / e - 1.0) * 100.0)
    };
    let hs = spec.horizons.clone();
    let mut events: Vec<EventRow> = univ
        .iter()
        .filter(|&&i| signal[i])
        .map(|&i| EventRow {
            date: bars[i].date,
            fwd: hs.iter().map(|&h| (fwd(i, h), false)).collect(),
        })
        .collect();
    let mut rows = Vec::new();
    let alpha = 0.05 / hs.len() as f64;
    for (hi, &h) in hs.iter().enumerate() {
        let pool_idx: Vec<usize> = univ
            .iter()
            .copied()
            .filter(|&i| fwd(i, h).is_some())
            .collect();
        let mut kept = Vec::new();
        let mut last: Option<usize> = None;
        for &i in pool_idx.iter().filter(|&&i| signal[i]) {
            if spec.non_overlapping && last.is_some_and(|l| i < l + h) {
                continue;
            }
            kept.push(i);
            last = Some(i);
        }
        for e in &mut events {
            if kept.iter().any(|&i| bars[i].date == e.date) {
                e.fwd[hi].1 = true;
            }
        }
        let side = |pick: &dyn Fn(usize) -> bool| -> Compare {
            let ev: Vec<f64> = kept
                .iter()
                .copied()
                .filter(|&i| pick(i))
                .filter_map(|i| fwd(i, h))
                .collect();
            let rest: Vec<f64> = pool_idx
                .iter()
                .copied()
                .filter(|&i| pick(i) && !signal[i])
                .filter_map(|i| fwd(i, h))
                .collect();
            let pool: Vec<f64> = pool_idx
                .iter()
                .copied()
                .filter(|&i| pick(i))
                .filter_map(|i| fwd(i, h))
                .collect();
            compare(&ev, &rest, &pool)
        };
        let all = side(&|_| true);
        let pool: Vec<f64> = pool_idx.iter().filter_map(|&i| fwd(i, h)).collect();
        let (boot_p, boot_lo, boot_hi) = match all.ev.mean {
            Some(m) => bootstrap(&pool, all.ev.n, m, 20_261_101 + h as u64),
            None => (None, None, None),
        };
        if all.ev.n < 30 {
            caveats.push(format!("fewer than 30 events at {h} sessions"));
        }
        rows.push(HorizonRow {
            h,
            bonferroni: all.welch_p.is_some_and(|p| p < alpha),
            ins: side(&|i| bars[i].date < split_date),
            oos: side(&|i| bars[i].date >= split_date),
            all,
            boot_p,
            boot_lo,
            boot_hi,
        });
    }
    if hs.len() > 1 {
        caveats.push(format!(
            "{} horizons tested: Bonferroni α = {:.4}",
            hs.len(),
            alpha
        ));
    }
    if hs.iter().any(|&h| h > 1) && !spec.non_overlapping {
        caveats.push("overlapping events are included: their returns are not independent".into());
    }
    caveats.push("closes are split-neutral raw prices (dividends not reinvested)".into());
    caveats.sort();
    caveats.dedup();
    let last_i = n - 1;
    let n_events = events.len();
    if events.len() > 1000 {
        events.drain(..events.len() - 1000);
    }
    Some(Hypo {
        horizons: rows,
        events,
        split_date: Some(split_date),
        evaluable: univ.len(),
        signals: n_events,
        active_now: evaluable[last_i].then_some(signal[last_i]),
        last_date: bars[last_i].date,
        caveats,
    })
}

/// Trades the signal at horizon `h` (same signal days as [`run`]).
#[must_use]
pub fn equity(
    spec: &HypoSpec,
    bars: &[DayBar],
    others: &HashMap<String, Vec<DayBar>>,
    h: usize,
) -> (Vec<EquityRow>, TradeStats) {
    let n = bars.len();
    let close: Vec<f64> = bars.iter().map(|b| b.close).collect();
    let mut vals: Vec<Vec<Option<bool>>> = Vec::new();
    for c in &spec.conds {
        match &c.on {
            None => vals.push(cond_values(&c.kind, bars)),
            Some(o) => {
                let Some(ob) = others.get(o) else {
                    return (Vec::new(), TradeStats::default());
                };
                let v = cond_values(&c.kind, ob);
                let at: HashMap<Date, Option<bool>> =
                    ob.iter().zip(v).map(|(b, x)| (b.date, x)).collect();
                vals.push(
                    bars.iter()
                        .map(|b| at.get(&b.date).copied().flatten())
                        .collect(),
                );
            }
        }
    }
    let ev: Vec<bool> = (0..n)
        .map(|i| vals.iter().all(|v| v[i].is_some()))
        .collect();
    let Some(start) = ev.iter().position(|x| *x) else {
        return (Vec::new(), TradeStats::default());
    };
    let sig: Vec<bool> = (0..n)
        .map(|i| ev[i] && vals.iter().all(|v| v[i] == Some(true)))
        .collect();
    let lag = usize::from(spec.next);
    let sgn = if spec.short { -1.0 } else { 1.0 };
    let mut out = Vec::with_capacity(n - start);
    let mut base = 1.0;
    let mut open: Option<(usize, usize)> = None;
    let mut last_exit = 0usize;
    let mut trades = Vec::new();
    let mut held = 0usize;
    for j in start..n {
        if open.is_none() && sig[j] {
            let (e, x) = (j + lag, j + lag + h);
            if e >= last_exit && x < n && e < n {
                open = Some((e, x));
            }
        }
        let mut cur = base;
        if let Some((e, x)) = open {
            if j > e {
                held += 1;
                cur = base * (1.0 + sgn * (close[j] / close[e] - 1.0));
            }
            if j == x {
                let r = (1.0 + sgn * (close[x] / close[e] - 1.0)) * (1.0 - spec.cost) - 1.0;
                base *= 1.0 + r;
                cur = base;
                trades.push(r);
                last_exit = x;
                open = None;
                // A signal on the exit day may re-enter.
                if sig[j] {
                    let (e2, x2) = (j + lag, j + lag + h);
                    if x2 < n && e2 < n {
                        open = Some((e2, x2));
                    }
                }
            }
        }
        out.push(EquityRow {
            date: bars[j].date,
            equity: cur,
            hold: close[j] / close[start],
        });
    }
    let dd = |xs: &mut dyn Iterator<Item = f64>| {
        let mut peak = f64::MIN;
        let mut m: f64 = 0.0;
        for v in xs {
            peak = peak.max(v);
            m = m.min(v / peak - 1.0);
        }
        m
    };
    let yrs = out
        .last()
        .zip(out.first())
        .and_then(|(l, f)| l.date.since(f.date).ok())
        .map_or(0.0, |s| f64::from(s.get_days()) / 365.25);
    let total = out.last().map(|r| r.equity - 1.0);
    let bh = out.last().map(|r| r.hold - 1.0);
    let cagr = |t: Option<f64>| {
        t.and_then(|t| (yrs > 0.25 && t > -1.0).then(|| (1.0 + t).powf(1.0 / yrs) - 1.0))
    };
    let stats = TradeStats {
        trades: trades.len(),
        win_rate: (!trades.is_empty())
            .then(|| trades.iter().filter(|r| **r > 0.0).count() as f64 / trades.len() as f64),
        avg: mean(&trades),
        total,
        cagr: cagr(total),
        max_dd: Some(dd(&mut out.iter().map(|r| r.equity))),
        exposure: Some(held as f64 / (out.len().max(2) - 1) as f64),
        bh_total: bh,
        bh_cagr: cagr(bh),
        bh_max_dd: Some(dd(&mut out.iter().map(|r| r.hold))),
    };
    (out, stats)
}

/// `hypo.horizons`: per horizon the event / rest statistics, tests and split halves.
///
/// # Errors
/// [`ArrowError`] on a schema mismatch (a bug).
pub fn horizons_batch(h: &Hypo) -> Result<RecordBatch, ArrowError> {
    let r = &h.horizons;
    table(vec![
        ("h", ints(r, |x| Some(x.h as i64))),
        ("n", ints(r, |x| Some(x.all.ev.n as i64))),
        ("mean", nums(r, |x| x.all.ev.mean)),
        ("median", nums(r, |x| x.all.ev.median)),
        ("hit", nums(r, |x| x.all.ev.hit)),
        ("p05", nums(r, |x| x.all.ev.p05)),
        ("p95", nums(r, |x| x.all.ev.p95)),
        ("u_mean", nums(r, |x| x.all.pool_mean)),
        ("u_hit", nums(r, |x| x.all.pool_hit)),
        ("excess", nums(r, |x| x.all.excess)),
        ("t", nums(r, |x| x.all.t)),
        ("p", nums(r, |x| x.all.p)),
        ("welch_p", nums(r, |x| x.all.welch_p)),
        ("boot_p", nums(r, |x| x.boot_p)),
        ("boot_lo", nums(r, |x| x.boot_lo)),
        ("boot_hi", nums(r, |x| x.boot_hi)),
        ("d", nums(r, |x| x.all.d)),
        ("bonferroni", ints(r, |x| Some(i64::from(x.bonferroni)))),
        ("is_n", ints(r, |x| Some(x.ins.ev.n as i64))),
        ("is_mean", nums(r, |x| x.ins.ev.mean)),
        ("is_welch_p", nums(r, |x| x.ins.welch_p)),
        ("oos_n", ints(r, |x| Some(x.oos.ev.n as i64))),
        ("oos_mean", nums(r, |x| x.oos.ev.mean)),
        ("oos_welch_p", nums(r, |x| x.oos.welch_p)),
        ("oos_excess", nums(r, |x| x.oos.excess)),
    ])
}

/// `hypo.events`: `date`, then `fwd_<h>` (%) and `used_<h>` (0/1) per horizon (newest
/// first).
///
/// # Errors
/// [`ArrowError`] on a schema mismatch (a bug).
pub fn events_batch(h: &Hypo) -> Result<RecordBatch, ArrowError> {
    let ev: Vec<&EventRow> = h.events.iter().rev().collect();
    let names: Vec<(String, String)> = h
        .horizons
        .iter()
        .map(|x| (format!("fwd_{}", x.h), format!("used_{}", x.h)))
        .collect();
    let mut cols = vec![("date", dates(&ev, |e| e.date))];
    for (i, (a, b)) in names.iter().enumerate() {
        cols.push((a.as_str(), nums(&ev, move |e| e.fwd[i].0)));
        cols.push((b.as_str(), ints(&ev, move |e| Some(i64::from(e.fwd[i].1)))));
    }
    table(cols)
}

/// `hypo.equity`: `date`, `equity`, `hold`.
///
/// # Errors
/// [`ArrowError`] on a schema mismatch (a bug).
pub fn equity_batch(rows: &[EquityRow]) -> Result<RecordBatch, ArrowError> {
    table(vec![
        ("date", dates(rows, |r| r.date)),
        ("equity", nums(rows, |r| Some(r.equity))),
        ("hold", nums(rows, |r| Some(r.hold))),
    ])
}

/// The 24-bin histogram of events and pool at horizon index `hi` (between the 1st and
/// 99th percentiles, edges clamped; counts as shares): `lo`, `hi`, `events`, `pool`.
///
/// # Errors
/// [`ArrowError`] on a schema mismatch (a bug).
pub fn hist_batch(
    spec: &HypoSpec,
    bars: &[DayBar],
    h: &Hypo,
    hi: usize,
) -> Result<RecordBatch, ArrowError> {
    let lag = usize::from(spec.next);
    let sgn = if spec.short { -1.0 } else { 1.0 };
    let hz = h.horizons.get(hi).map_or(1, |x| x.h);
    let ev: Vec<f64> = h
        .events
        .iter()
        .filter(|e| e.fwd.get(hi).is_some_and(|f| f.1))
        .filter_map(|e| e.fwd[hi].0)
        .collect();
    let pool: Vec<f64> = (0..bars.len())
        .filter_map(|i| {
            let e = bars.get(i + lag)?.close;
            let x = bars.get(i + lag + hz)?.close;
            Some(sgn * (x / e - 1.0) * 100.0)
        })
        .collect();
    let mut all: Vec<f64> = pool.iter().chain(&ev).copied().collect();
    all.sort_by(f64::total_cmp);
    let (lo, top) = (
        quant(&all, 0.01).unwrap_or(-1.0),
        quant(&all, 0.99).unwrap_or(1.0),
    );
    let width = if top > lo { (top - lo) / 24.0 } else { 1.0 };
    let count = |xs: &[f64]| -> Vec<f64> {
        let mut c = [0.0; 24];
        for x in xs {
            let b = (((x - lo) / width).floor().max(0.0) as usize).min(23);
            c[b] += 1.0;
        }
        let n = xs.len().max(1) as f64;
        c.iter().map(|v| v / n).collect()
    };
    let (ce, cp) = (count(&ev), count(&pool));
    let idx: Vec<usize> = (0..24).collect();
    table(vec![
        ("lo", nums(&idx, |&i| Some(lo + width * i as f64))),
        ("hi", nums(&idx, |&i| Some(lo + width * (i + 1) as f64))),
        ("events", nums(&idx, |&i| Some(ce[i]))),
        ("pool", nums(&idx, |&i| Some(cp[i]))),
    ])
}

/// The condition texts (for the status).
#[must_use]
pub fn cond_texts(spec: &HypoSpec) -> Vec<String> {
    spec.conds.iter().map(HypoCond::text).collect()
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;
    use crate::quant::test_noise::noise;
    use jiff::ToSpan;

    /// A series that rises the day after every Monday.
    fn bars() -> Vec<DayBar> {
        let z = noise(1_500, 3);
        let mut d = Date::constant(2019, 1, 1);
        let mut c = 100.0;
        let mut out = Vec::new();
        let mut prev_monday = false;
        for e in z {
            if !matches!(
                d.weekday(),
                jiff::civil::Weekday::Saturday | jiff::civil::Weekday::Sunday
            ) {
                let r = 0.01 * e + if prev_monday { 0.01 } else { 0.0 };
                c *= f64::exp(r);
                out.push(DayBar {
                    date: d,
                    open: c,
                    high: c,
                    low: c,
                    close: c,
                    volume: 1.0,
                });
                prev_monday = d.weekday() == jiff::civil::Weekday::Monday;
            }
            d = d.checked_add(1.day()).unwrap();
        }
        out
    }

    #[test]
    fn monday_effect_is_found_and_split() {
        let b = bars();
        let spec = HypoSpec {
            conds: vec![HypoCond::parse("dow:1").unwrap()],
            horizons: vec![1, 5],
            non_overlapping: true,
            next: false,
            split: Split::Share(0.7),
            short: false,
            cost: 0.0,
        };
        let h = run(&spec, &b, &HashMap::new()).unwrap();
        let h1 = &h.horizons[0];
        assert!(h1.all.ev.mean.unwrap() > 0.7, "{:?}", h1.all.ev.mean);
        assert!(h1.all.welch_p.unwrap() < 0.001);
        assert!(h1.boot_p.unwrap() < 0.01);
        assert!(h1.bonferroni);
        assert!(h1.ins.ev.n > h1.oos.ev.n && h1.oos.ev.n > 0);
        assert_eq!(h.signals, h.events.len());
        let (eq, st) = equity(&spec, &b, &HashMap::new(), 1);
        assert!(st.trades > 200);
        assert!(st.total.unwrap() > 1.0 && st.win_rate.unwrap() > 0.6);
        assert_eq!(eq.len(), b.len());
        assert_eq!(hist_batch(&spec, &b, &h, 0).unwrap().num_rows(), 24);
        assert_eq!(events_batch(&h).unwrap().num_columns(), 5);
    }

    #[test]
    fn conditions_parse() {
        assert!(HypoCond::parse("ret:1:<=:-2@BBG000000001")
            .unwrap()
            .on
            .is_some());
        assert!(HypoCond::parse("ma:200:above").is_ok());
        assert!(HypoCond::parse("ma:above").is_err());
        assert!(HypoCond::parse("rsi:14:<:30").is_ok());
        assert!(HypoCond::parse("vol:stress").is_ok());
        assert!(HypoCond::parse("regime:4:alta,lateral").is_ok());
        assert!(HypoCond::parse("dow:9").is_err());
        assert!(HypoCond::parse("x").is_err());
    }
}
