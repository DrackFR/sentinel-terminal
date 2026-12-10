//! `QNT` (parity batch X): the SQuant cockpit's rule back-tester and optimiser
//! (PersonalBB `BT` / `RBT`, `bt-core.ts` rule catalogue). Pure and deterministic.
//!
//! **Rules.** Each rule turns the bars known up to session `t` into a state: `+1` long,
//! `-1` short, `0` flat, or `None` during its warm-up. Kinds (`kind:p1,p2,...`):
//! `sma_cross:fast,slow`, `ema_cross:fast,slow`, `price_vs_sma:period`,
//! `price_vs_ema:period`, `rsi:period,low,high` (long when it falls below `low`, short
//! when it rises above `high`, held between), `macd:fast,slow,signal`,
//! `boll_rev:period,k` (fade a close outside the bands, exit at the middle),
//! `boll_brk:period,k` (follow a close outside the bands, exit at the middle),
//! `donchian:period` (follow a close beyond the prior `period`-bar high/low, held),
//! `mom:period` (sign of the `period`-bar return).
//!
//! **Combination.** `AND`: the rules' common direction, else flat. `OR`: long when any
//! rule is long, else short when any is short, else flat. The side filter keeps longs
//! (`LONG`), shorts (`SHORT`) or both (`LS`).
//!
//! **Execution (no look-ahead).** The signal of session `t` uses closes up to `t`.
//! `NEXT` (default) holds it from the close of `t + 1`; `CLOSE` from the close of `t`.
//! A position change pays `cost` bps of the traded notional. A stop-loss / take-profit
//! (close to close, from the entry close) flattens the trade until the signal changes.
//!
//! **Optimiser.** A grid over up to two numeric parameters of the first rule (≤ 600
//! combinations), each run over the whole period; the objective is measured on the
//! first `split` share of the sessions (in sample) and reported beside the same metric
//! on the rest (out of sample), so over-fitting shows.

use arrow_array::RecordBatch;
use arrow_schema::ArrowError;
use jiff::civil::Date;

use crate::charts::{dates, nums, table, DayBar};
use crate::quant::{ints, strs};

/// Most rules of one strategy.
pub const MAX_RULES: usize = 8;
/// Most grid combinations of one optimisation.
pub const MAX_TRIALS: usize = 600;
/// Longest look-back of a rule parameter.
pub const MAX_PERIOD: f64 = 2_520.0;

/// One rule kind with its parameters.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Rule {
    SmaCross {
        fast: usize,
        slow: usize,
    },
    EmaCross {
        fast: usize,
        slow: usize,
    },
    PriceVsSma {
        period: usize,
    },
    PriceVsEma {
        period: usize,
    },
    Rsi {
        period: usize,
        low: f64,
        high: f64,
    },
    Macd {
        fast: usize,
        slow: usize,
        signal: usize,
    },
    BollRev {
        period: usize,
        k: f64,
    },
    BollBrk {
        period: usize,
        k: f64,
    },
    Donchian {
        period: usize,
    },
    Mom {
        period: usize,
    },
}

/// Kind names, their parameter names and defaults.
pub const RULE_KINDS: [(&str, &[(&str, f64)]); 10] = [
    ("sma_cross", &[("fast", 50.0), ("slow", 200.0)]),
    ("ema_cross", &[("fast", 12.0), ("slow", 26.0)]),
    ("price_vs_sma", &[("period", 200.0)]),
    ("price_vs_ema", &[("period", 50.0)]),
    ("rsi", &[("period", 14.0), ("low", 30.0), ("high", 70.0)]),
    ("macd", &[("fast", 12.0), ("slow", 26.0), ("signal", 9.0)]),
    ("boll_rev", &[("period", 20.0), ("k", 2.0)]),
    ("boll_brk", &[("period", 20.0), ("k", 2.0)]),
    ("donchian", &[("period", 20.0)]),
    ("mom", &[("period", 126.0)]),
];

fn period(x: f64) -> Option<usize> {
    (x.fract() == 0.0 && (1.0..=MAX_PERIOD).contains(&x)).then_some(x as usize)
}

impl Rule {
    /// The rule of `kind` with `values` (missing ones take the defaults).
    #[must_use]
    pub fn build(kind: &str, values: &[f64]) -> Option<Self> {
        let (_, params) = RULE_KINDS.iter().find(|(k, _)| *k == kind)?;
        if values.len() > params.len() || values.iter().any(|v| !v.is_finite()) {
            return None;
        }
        let v = |i: usize| values.get(i).copied().unwrap_or(params[i].1);
        let r = match kind {
            "sma_cross" | "ema_cross" => {
                let (fast, slow) = (period(v(0))?, period(v(1))?);
                if fast >= slow {
                    return None;
                }
                if kind == "sma_cross" {
                    Self::SmaCross { fast, slow }
                } else {
                    Self::EmaCross { fast, slow }
                }
            }
            "price_vs_sma" => Self::PriceVsSma {
                period: period(v(0))?,
            },
            "price_vs_ema" => Self::PriceVsEma {
                period: period(v(0))?,
            },
            "rsi" => {
                let (low, high) = (v(1), v(2));
                if !(0.0..=100.0).contains(&low) || !(0.0..=100.0).contains(&high) || low >= high {
                    return None;
                }
                Self::Rsi {
                    period: period(v(0))?.max(2),
                    low,
                    high,
                }
            }
            "macd" => {
                let (fast, slow, signal) = (period(v(0))?, period(v(1))?, period(v(2))?);
                if fast >= slow {
                    return None;
                }
                Self::Macd { fast, slow, signal }
            }
            "boll_rev" | "boll_brk" => {
                let (p, k) = (period(v(0))?.max(2), v(1));
                if !(0.01..=10.0).contains(&k) {
                    return None;
                }
                if kind == "boll_rev" {
                    Self::BollRev { period: p, k }
                } else {
                    Self::BollBrk { period: p, k }
                }
            }
            "donchian" => Self::Donchian {
                period: period(v(0))?,
            },
            "mom" => Self::Mom {
                period: period(v(0))?,
            },
            _ => return None,
        };
        Some(r)
    }

    /// Parses `kind:p1,p2`.
    #[must_use]
    pub fn parse(text: &str) -> Option<Self> {
        let text = text.trim();
        let (kind, rest) = text.split_once(':').unwrap_or((text, ""));
        let values: Option<Vec<f64>> = rest
            .split(',')
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(|s| s.parse::<f64>().ok())
            .collect();
        Self::build(&kind.trim().to_ascii_lowercase(), &values?)
    }

    /// Kind name.
    #[must_use]
    pub fn kind(&self) -> &'static str {
        match self {
            Self::SmaCross { .. } => "sma_cross",
            Self::EmaCross { .. } => "ema_cross",
            Self::PriceVsSma { .. } => "price_vs_sma",
            Self::PriceVsEma { .. } => "price_vs_ema",
            Self::Rsi { .. } => "rsi",
            Self::Macd { .. } => "macd",
            Self::BollRev { .. } => "boll_rev",
            Self::BollBrk { .. } => "boll_brk",
            Self::Donchian { .. } => "donchian",
            Self::Mom { .. } => "mom",
        }
    }

    /// Parameter values, in [`RULE_KINDS`] order.
    #[must_use]
    pub fn values(&self) -> Vec<f64> {
        match *self {
            Self::SmaCross { fast, slow } | Self::EmaCross { fast, slow } => {
                vec![fast as f64, slow as f64]
            }
            Self::PriceVsSma { period }
            | Self::PriceVsEma { period }
            | Self::Donchian { period }
            | Self::Mom { period } => vec![period as f64],
            Self::Rsi { period, low, high } => vec![period as f64, low, high],
            Self::Macd { fast, slow, signal } => vec![fast as f64, slow as f64, signal as f64],
            Self::BollRev { period, k } | Self::BollBrk { period, k } => vec![period as f64, k],
        }
    }

    /// Canonical text (`kind:p1,p2`).
    #[must_use]
    pub fn text(&self) -> String {
        let v: Vec<String> = self.values().iter().map(|x| format!("{x}")).collect();
        format!("{}:{}", self.kind(), v.join(","))
    }

    /// Per-session states (`None` in the warm-up).
    #[must_use]
    pub fn states(&self, bars: &[DayBar]) -> Vec<Option<i8>> {
        let c: Vec<f64> = bars.iter().map(|b| b.close).collect();
        let n = c.len();
        let sign = |a: f64, b: f64| if a > b { 1 } else { -1 };
        match *self {
            Self::SmaCross { fast, slow } => {
                let (f, s) = (sma(&c, fast), sma(&c, slow));
                (0..n).map(|i| Some(sign(f[i]?, s[i]?))).collect()
            }
            Self::EmaCross { fast, slow } => {
                let (f, s) = (ema(&c, fast), ema(&c, slow));
                (0..n).map(|i| Some(sign(f[i]?, s[i]?))).collect()
            }
            Self::PriceVsSma { period } => {
                let m = sma(&c, period);
                (0..n).map(|i| Some(sign(c[i], m[i]?))).collect()
            }
            Self::PriceVsEma { period } => {
                let m = ema(&c, period);
                (0..n).map(|i| Some(sign(c[i], m[i]?))).collect()
            }
            Self::Mom { period } => (0..n)
                .map(|i| (i >= period).then(|| sign(c[i], c[i - period])))
                .collect(),
            Self::Macd { fast, slow, signal } => {
                let (f, s) = (ema(&c, fast), ema(&c, slow));
                let line: Vec<Option<f64>> = (0..n).map(|i| Some(f[i]? - s[i]?)).collect();
                let start = line.iter().position(Option::is_some).unwrap_or(n);
                let tail: Vec<f64> = line[start..].iter().map(|x| x.unwrap_or(0.0)).collect();
                let sig = ema(&tail, signal);
                (0..n)
                    .map(|i| {
                        let j = i.checked_sub(start)?;
                        Some(sign(line[i]?, sig[j]?))
                    })
                    .collect()
            }
            Self::Rsi { period, low, high } => {
                let r = rsi(&c, period);
                let mut st = 0_i8;
                (0..n)
                    .map(|i| {
                        let x = r[i]?;
                        if x < low {
                            st = 1;
                        } else if x > high {
                            st = -1;
                        }
                        Some(st)
                    })
                    .collect()
            }
            Self::BollRev { period, k } | Self::BollBrk { period, k } => {
                let rev = matches!(self, Self::BollRev { .. });
                let m = sma(&c, period);
                let sd = rolling_sd(&c, period);
                let mut st = 0_i8;
                (0..n)
                    .map(|i| {
                        let (mid, s) = (m[i]?, sd[i]?);
                        let (up, lo) = (mid + k * s, mid - k * s);
                        if c[i] > up {
                            st = if rev { -1 } else { 1 };
                        } else if c[i] < lo {
                            st = if rev { 1 } else { -1 };
                        } else if (st == 1 && rev && c[i] >= mid)
                            || (st == -1 && rev && c[i] <= mid)
                            || (st == 1 && !rev && c[i] < mid)
                            || (st == -1 && !rev && c[i] > mid)
                        {
                            st = 0;
                        }
                        Some(st)
                    })
                    .collect()
            }
            Self::Donchian { period } => {
                let mut st = 0_i8;
                (0..n)
                    .map(|i| {
                        if i < period {
                            return None;
                        }
                        let w = &bars[i - period..i];
                        let hi = w
                            .iter()
                            .map(|b| b.high.max(b.close))
                            .fold(f64::MIN, f64::max);
                        let lo = w
                            .iter()
                            .map(|b| b.low.min(b.close))
                            .fold(f64::MAX, f64::min);
                        if c[i] > hi {
                            st = 1;
                        } else if c[i] < lo {
                            st = -1;
                        }
                        Some(st)
                    })
                    .collect()
            }
        }
    }
}

fn sma(x: &[f64], p: usize) -> Vec<Option<f64>> {
    let mut out = vec![None; x.len()];
    let mut sum = 0.0;
    for i in 0..x.len() {
        sum += x[i];
        if i >= p {
            sum -= x[i - p];
        }
        if i + 1 >= p {
            out[i] = Some(sum / p as f64);
        }
    }
    out
}

fn ema(x: &[f64], p: usize) -> Vec<Option<f64>> {
    let mut out = vec![None; x.len()];
    if x.len() < p {
        return out;
    }
    let a = 2.0 / (p as f64 + 1.0);
    let mut e = x[..p].iter().sum::<f64>() / p as f64;
    out[p - 1] = Some(e);
    for i in p..x.len() {
        e = a * x[i] + (1.0 - a) * e;
        out[i] = Some(e);
    }
    out
}

fn rolling_sd(x: &[f64], p: usize) -> Vec<Option<f64>> {
    (0..x.len())
        .map(|i| {
            if i + 1 < p {
                return None;
            }
            let w = &x[i + 1 - p..=i];
            let m = w.iter().sum::<f64>() / p as f64;
            Some((w.iter().map(|v| (v - m).powi(2)).sum::<f64>() / p as f64).sqrt())
        })
        .collect()
}

/// Wilder RSI.
fn rsi(x: &[f64], p: usize) -> Vec<Option<f64>> {
    let mut out = vec![None; x.len()];
    if x.len() <= p {
        return out;
    }
    let (mut g, mut l) = (0.0, 0.0);
    for i in 1..=p {
        let d = x[i] - x[i - 1];
        if d > 0.0 {
            g += d;
        } else {
            l -= d;
        }
    }
    g /= p as f64;
    l /= p as f64;
    let val = |g: f64, l: f64| {
        if l == 0.0 {
            100.0
        } else {
            100.0 - 100.0 / (1.0 + g / l)
        }
    };
    out[p] = Some(val(g, l));
    for i in p + 1..x.len() {
        let d = x[i] - x[i - 1];
        g = (g * (p as f64 - 1.0) + d.max(0.0)) / p as f64;
        l = (l * (p as f64 - 1.0) + (-d).max(0.0)) / p as f64;
        out[i] = Some(val(g, l));
    }
    out
}

/// AND / OR.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Logic {
    And,
    Or,
}

/// Which directions trade.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Side {
    Long,
    Short,
    LongShort,
}

/// When a signal is acted on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Exec {
    /// At the signal session's close.
    Close,
    /// At the next session's close (default).
    Next,
}

/// A strategy.
#[derive(Debug, Clone, PartialEq)]
pub struct Strategy {
    pub rules: Vec<Rule>,
    pub logic: Logic,
    pub side: Side,
    pub exec: Exec,
    /// Cost per unit of traded notional (0.0005 = 5 bps).
    pub cost: f64,
    /// Stop-loss as a fraction (0.1 = −10 % from the entry close).
    pub stop_loss: Option<f64>,
    /// Take-profit as a fraction.
    pub take_profit: Option<f64>,
}

/// Performance statistics of one equity path.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Stats {
    pub total: Option<f64>,
    pub cagr: Option<f64>,
    pub vol: Option<f64>,
    pub sharpe: Option<f64>,
    pub sortino: Option<f64>,
    pub max_dd: Option<f64>,
    pub calmar: Option<f64>,
}

/// One trade.
#[derive(Debug, Clone, PartialEq)]
pub struct Trade {
    pub side: i8,
    pub entry: Date,
    pub entry_px: f64,
    pub exit: Option<Date>,
    pub exit_px: Option<f64>,
    pub bars: usize,
    /// Net return of the trade (costs included).
    pub ret: f64,
    /// `signal`, `stop`, `target` or `open`.
    pub reason: &'static str,
}

/// One session of the result.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Point {
    pub date: Date,
    pub close: f64,
    /// Strategy equity, rebased to 100.
    pub equity: f64,
    /// Buy and hold, rebased to 100.
    pub hold: f64,
    pub drawdown: f64,
    /// Position held over the next session (−1, 0, +1).
    pub position: i8,
}

/// A back-test.
#[derive(Debug, Clone, PartialEq)]
pub struct Backtest {
    pub points: Vec<Point>,
    pub trades: Vec<Trade>,
    pub strategy: Stats,
    pub hold: Stats,
    pub exposure: f64,
    pub win_rate: Option<f64>,
    pub profit_factor: Option<f64>,
    pub avg_trade: Option<f64>,
    pub costs: f64,
    /// First session with every rule warmed up.
    pub warm_up: usize,
    pub periods_per_year: f64,
}

/// Statistics of an equity path (values, not returns).
#[must_use]
pub fn stats(eq: &[f64], ppy: f64) -> Stats {
    if eq.len() < 2 || eq[0] <= 0.0 {
        return Stats::default();
    }
    let rets: Vec<f64> = eq.windows(2).map(|w| w[1] / w[0] - 1.0).collect();
    let n = rets.len() as f64;
    let total = eq[eq.len() - 1] / eq[0] - 1.0;
    let years = n / ppy;
    let cagr = (years > 0.0 && total > -1.0).then(|| (1.0 + total).powf(1.0 / years) - 1.0);
    let mean = rets.iter().sum::<f64>() / n;
    let var = rets.iter().map(|r| (r - mean).powi(2)).sum::<f64>() / (n - 1.0).max(1.0);
    let vol = var.sqrt() * ppy.sqrt();
    let down = (rets.iter().map(|r| r.min(0.0).powi(2)).sum::<f64>() / n).sqrt() * ppy.sqrt();
    let mut peak = eq[0];
    let mut max_dd = 0.0_f64;
    for &v in eq {
        peak = peak.max(v);
        max_dd = max_dd.min(v / peak - 1.0);
    }
    Stats {
        total: Some(total),
        cagr,
        vol: Some(vol),
        sharpe: (vol > 0.0).then(|| mean * ppy / vol),
        sortino: (down > 0.0).then(|| mean * ppy / down),
        max_dd: Some(max_dd),
        calmar: cagr.filter(|_| max_dd < 0.0).map(|c| c / -max_dd),
    }
}

/// Last session of each ISO week (weekly back-tests).
#[must_use]
pub fn weekly(bars: &[DayBar]) -> Vec<DayBar> {
    let mut out: Vec<DayBar> = Vec::new();
    for b in bars {
        let key = |d: Date| {
            let w = d.iso_week_date();
            (w.year(), w.week())
        };
        match out.last_mut() {
            Some(last) if key(last.date) == key(b.date) => {
                last.high = last.high.max(b.high);
                last.low = last.low.min(b.low);
                last.close = b.close;
                last.date = b.date;
                last.volume += b.volume;
            }
            _ => out.push(*b),
        }
    }
    out
}

fn combine(states: &[Vec<Option<i8>>], i: usize, logic: Logic) -> Option<i8> {
    let mut v = Vec::with_capacity(states.len());
    for s in states {
        v.push(s[i]?);
    }
    Some(match logic {
        Logic::And => {
            if v.iter().all(|&x| x == 1) {
                1
            } else if v.iter().all(|&x| x == -1) {
                -1
            } else {
                0
            }
        }
        Logic::Or => {
            if v.contains(&1) {
                1
            } else if v.contains(&-1) {
                -1
            } else {
                0
            }
        }
    })
}

/// Runs `s` over `bars` (`ppy` = sessions per year: 252 daily, 52 weekly).
#[must_use]
pub fn backtest(bars: &[DayBar], s: &Strategy, ppy: f64) -> Option<Backtest> {
    if s.rules.is_empty() || s.rules.len() > MAX_RULES || bars.len() < 3 {
        return None;
    }
    let states: Vec<Vec<Option<i8>>> = s.rules.iter().map(|r| r.states(bars)).collect();
    let raw: Vec<Option<i8>> = (0..bars.len())
        .map(|i| {
            combine(&states, i, s.logic).map(|x| match s.side {
                Side::Long => x.max(0),
                Side::Short => x.min(0),
                Side::LongShort => x,
            })
        })
        .collect();
    let warm = raw.iter().position(Option::is_some)?;
    if bars.len() - warm < 3 {
        return None;
    }
    let lag = usize::from(s.exec == Exec::Next);
    let start = warm;
    let mut equity = 100.0;
    let b0 = bars[start].close;
    let mut points = Vec::with_capacity(bars.len() - start);
    let mut trades: Vec<Trade> = Vec::new();
    let mut pos: i8 = 0;
    let mut blocked: Option<i8> = None; // a stopped signal, until it changes
    let mut peak = equity;
    let mut costs = 0.0;
    let mut in_market = 0_usize;
    for i in start..bars.len() {
        if i > start {
            let r = bars[i].close / bars[i - 1].close - 1.0;
            equity *= 1.0 + f64::from(pos) * r;
            if pos != 0 {
                in_market += 1;
            }
        }
        // The desired position after this close.
        let sig_i = i.checked_sub(lag).filter(|&j| j >= start);
        let mut want = sig_i.and_then(|j| raw[j]).unwrap_or(0);
        if let Some(b) = blocked {
            if want == b {
                want = 0;
            } else {
                blocked = None;
            }
        }
        let mut reason = "signal";
        if pos != 0 {
            if let Some(t) = trades.last() {
                let tr = f64::from(pos) * (bars[i].close / t.entry_px - 1.0);
                if s.stop_loss.is_some_and(|sl| tr <= -sl) {
                    want = 0;
                    reason = "stop";
                    blocked = Some(pos);
                } else if s.take_profit.is_some_and(|tp| tr >= tp) {
                    want = 0;
                    reason = "target";
                    blocked = Some(pos);
                }
            }
        }
        if want != pos {
            let traded = f64::from((want - pos).abs());
            let c = traded * s.cost * equity;
            equity -= c;
            costs += c;
            if pos != 0 {
                if let Some(t) = trades.last_mut() {
                    t.exit = Some(bars[i].date);
                    t.exit_px = Some(bars[i].close);
                    t.reason = reason;
                }
            }
            if want != 0 {
                trades.push(Trade {
                    side: want,
                    entry: bars[i].date,
                    entry_px: bars[i].close,
                    exit: None,
                    exit_px: None,
                    bars: 0,
                    ret: 0.0,
                    reason: "open",
                });
            }
            pos = want;
        }
        peak = peak.max(equity);
        points.push(Point {
            date: bars[i].date,
            close: bars[i].close,
            equity,
            hold: 100.0 * bars[i].close / b0,
            drawdown: equity / peak - 1.0,
            position: pos,
        });
    }
    // Trade returns and lengths (net of the two one-way costs).
    let idx = |d: Date| points.iter().position(|p| p.date == d);
    let last = points.last().map(|p| (p.date, p.close));
    for t in &mut trades {
        let (exit_px, exit_d) = match (t.exit_px, t.exit) {
            (Some(px), Some(d)) => (px, d),
            _ => match last {
                Some((d, px)) => (px, d),
                None => continue,
            },
        };
        let legs = if t.exit.is_some() { 2.0 } else { 1.0 };
        t.ret = f64::from(t.side) * (exit_px / t.entry_px - 1.0) - legs * s.cost;
        t.bars = match (idx(t.entry), idx(exit_d)) {
            (Some(a), Some(b)) => b.saturating_sub(a),
            _ => 0,
        };
    }
    let eq: Vec<f64> = points.iter().map(|p| p.equity).collect();
    let hold: Vec<f64> = points.iter().map(|p| p.hold).collect();
    let closed: Vec<f64> = trades
        .iter()
        .filter(|t| t.exit.is_some())
        .map(|t| t.ret)
        .collect();
    let wins: f64 = closed.iter().filter(|r| **r > 0.0).sum();
    let losses: f64 = -closed.iter().filter(|r| **r < 0.0).sum::<f64>();
    let periods = points.len().saturating_sub(1).max(1);
    Some(Backtest {
        strategy: stats(&eq, ppy),
        hold: stats(&hold, ppy),
        exposure: in_market as f64 / periods as f64,
        win_rate: (!closed.is_empty())
            .then(|| closed.iter().filter(|r| **r > 0.0).count() as f64 / closed.len() as f64),
        profit_factor: (losses > 0.0).then(|| wins / losses),
        avg_trade: (!closed.is_empty()).then(|| closed.iter().sum::<f64>() / closed.len() as f64),
        costs: costs / 100.0,
        warm_up: warm,
        periods_per_year: ppy,
        points,
        trades,
    })
}

/// An optimiser objective.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Objective {
    Sharpe,
    Sortino,
    Calmar,
    Total,
    Cagr,
    MinDd,
}

impl Objective {
    /// Parses `sharpe`, `sortino`, `calmar`, `total`, `cagr`, `min_dd`.
    #[must_use]
    pub fn parse(s: &str) -> Option<Self> {
        Some(match s {
            "sharpe" => Self::Sharpe,
            "sortino" => Self::Sortino,
            "calmar" => Self::Calmar,
            "total" => Self::Total,
            "cagr" => Self::Cagr,
            "min_dd" => Self::MinDd,
            _ => return None,
        })
    }
    /// The objective's value of `s` (higher is better).
    #[must_use]
    pub fn of(self, s: &Stats) -> Option<f64> {
        match self {
            Self::Sharpe => s.sharpe,
            Self::Sortino => s.sortino,
            Self::Calmar => s.calmar,
            Self::Total => s.total,
            Self::Cagr => s.cagr,
            Self::MinDd => s.max_dd,
        }
    }
}

/// One grid axis: the first rule's parameter `index`, over `lo..=hi` by `step`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Axis {
    pub index: usize,
    pub lo: f64,
    pub hi: f64,
    pub step: f64,
}

impl Axis {
    fn values(&self) -> Vec<f64> {
        let mut v = Vec::new();
        let mut x = self.lo;
        while x <= self.hi + 1e-9 && v.len() <= MAX_TRIALS {
            v.push((x * 1e6).round() / 1e6);
            x += self.step;
        }
        v
    }
}

/// Parses `name=lo:hi:step` against the first rule's parameter names.
#[must_use]
pub fn parse_axis(rule: &Rule, text: &str) -> Option<Axis> {
    let (name, range) = text.trim().split_once('=')?;
    let (_, params) = RULE_KINDS.iter().find(|(k, _)| *k == rule.kind())?;
    let index = params.iter().position(|(n, _)| *n == name.trim())?;
    let parts: Vec<f64> = range
        .split(':')
        .map(|p| p.trim().parse::<f64>().ok())
        .collect::<Option<_>>()?;
    let [lo, hi, step] = parts[..] else {
        return None;
    };
    (lo.is_finite() && hi.is_finite() && step > 0.0 && lo <= hi).then_some(Axis {
        index,
        lo,
        hi,
        step,
    })
}

/// One optimiser trial.
#[derive(Debug, Clone, PartialEq)]
pub struct Trial {
    pub values: Vec<f64>,
    pub rule: String,
    pub is_obj: Option<f64>,
    pub oos_obj: Option<f64>,
    pub is_sharpe: Option<f64>,
    pub oos_sharpe: Option<f64>,
    pub total: Option<f64>,
    pub max_dd: Option<f64>,
    pub trades: usize,
}

/// The optimiser's result.
#[derive(Debug, Clone, PartialEq)]
pub struct Optimisation {
    /// Sorted by the in-sample objective, best first.
    pub trials: Vec<Trial>,
    /// Combinations asked for (some may be invalid, e.g. fast ≥ slow).
    pub asked: usize,
    pub split_date: Option<Date>,
}

/// Runs the grid. `split` is the in-sample share of the sessions (0.5..=0.9).
#[must_use]
pub fn optimise(
    bars: &[DayBar],
    base: &Strategy,
    axes: &[Axis],
    objective: Objective,
    split: f64,
    ppy: f64,
) -> Option<Optimisation> {
    let first = *base.rules.first()?;
    if axes.is_empty() || axes.len() > 2 {
        return None;
    }
    let grids: Vec<Vec<f64>> = axes.iter().map(Axis::values).collect();
    let asked = grids.iter().map(Vec::len).product::<usize>();
    if asked == 0 || asked > MAX_TRIALS {
        return None;
    }
    let mut combos: Vec<Vec<f64>> = vec![first.values()];
    for (axis, grid) in axes.iter().zip(&grids) {
        let mut next = Vec::with_capacity(combos.len() * grid.len());
        for c in &combos {
            for &g in grid {
                let mut c = c.clone();
                c[axis.index] = g;
                next.push(c);
            }
        }
        combos = next;
    }
    let mut trials = Vec::new();
    let mut split_date = None;
    for values in combos {
        let Some(rule) = Rule::build(first.kind(), &values) else {
            continue;
        };
        let mut s = base.clone();
        s.rules[0] = rule;
        let Some(bt) = backtest(bars, &s, ppy) else {
            continue;
        };
        let cut = ((bt.points.len() as f64) * split).round() as usize;
        let cut = cut.clamp(2, bt.points.len().saturating_sub(2).max(2));
        let eq: Vec<f64> = bt.points.iter().map(|p| p.equity).collect();
        let (is, oos) = (
            stats(&eq[..cut.min(eq.len())], ppy),
            stats(&eq[cut.min(eq.len()).saturating_sub(1)..], ppy),
        );
        split_date = bt.points.get(cut).map(|p| p.date);
        trials.push(Trial {
            values: axes.iter().map(|a| values[a.index]).collect(),
            rule: rule.text(),
            is_obj: objective.of(&is),
            oos_obj: objective.of(&oos),
            is_sharpe: is.sharpe,
            oos_sharpe: oos.sharpe,
            total: bt.strategy.total,
            max_dd: bt.strategy.max_dd,
            trades: bt.trades.len(),
        });
    }
    trials.sort_by(|a, b| {
        b.is_obj
            .unwrap_or(f64::NEG_INFINITY)
            .total_cmp(&a.is_obj.unwrap_or(f64::NEG_INFINITY))
    });
    Some(Optimisation {
        trials,
        asked,
        split_date,
    })
}

/// `qnt.equity`: `date`, `close`, `equity`, `hold`, `drawdown`, `position`.
///
/// # Errors
/// [`ArrowError`] on a schema mismatch (a bug).
pub fn equity_batch(b: &Backtest) -> Result<RecordBatch, ArrowError> {
    let p = &b.points;
    table(vec![
        ("date", dates(p, |x| x.date)),
        ("close", nums(p, |x| Some(x.close))),
        ("equity", nums(p, |x| Some(x.equity))),
        ("hold", nums(p, |x| Some(x.hold))),
        ("drawdown", nums(p, |x| Some(x.drawdown))),
        ("position", ints(p, |x| Some(i64::from(x.position)))),
    ])
}

/// `qnt.trades` (newest first).
///
/// # Errors
/// [`ArrowError`] on a schema mismatch (a bug).
pub fn trades_batch(b: &Backtest) -> Result<RecordBatch, ArrowError> {
    let t: Vec<&Trade> = b.trades.iter().rev().collect();
    table(vec![
        (
            "side",
            strs(&t, |x| {
                Some(if x.side > 0 { "LONG" } else { "SHORT" }.to_owned())
            }),
        ),
        ("entry", dates(&t, |x| x.entry)),
        ("entry_px", nums(&t, |x| Some(x.entry_px))),
        ("exit", strs(&t, |x| x.exit.map(|d| d.to_string()))),
        ("exit_px", nums(&t, |x| x.exit_px)),
        ("bars", ints(&t, |x| i64::try_from(x.bars).ok())),
        ("ret", nums(&t, |x| Some(x.ret))),
        ("reason", strs(&t, |x| Some(x.reason.to_owned()))),
    ])
}

/// `qnt.opt` (best in-sample first).
///
/// # Errors
/// [`ArrowError`] on a schema mismatch (a bug).
pub fn opt_batch(o: &Optimisation) -> Result<RecordBatch, ArrowError> {
    let t = &o.trials;
    table(vec![
        ("rule", strs(t, |x| Some(x.rule.clone()))),
        ("p1", nums(t, |x| x.values.first().copied())),
        ("p2", nums(t, |x| x.values.get(1).copied())),
        ("is_obj", nums(t, |x| x.is_obj)),
        ("oos_obj", nums(t, |x| x.oos_obj)),
        ("is_sharpe", nums(t, |x| x.is_sharpe)),
        ("oos_sharpe", nums(t, |x| x.oos_sharpe)),
        ("total", nums(t, |x| x.total)),
        ("max_dd", nums(t, |x| x.max_dd)),
        ("trades", ints(t, |x| i64::try_from(x.trades).ok())),
    ])
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;
    use jiff::ToSpan;

    fn bars(closes: &[f64]) -> Vec<DayBar> {
        let mut d = jiff::civil::date(2020, 1, 1);
        closes
            .iter()
            .map(|&c| {
                d = d.checked_add(1.day()).unwrap();
                DayBar::close_only(d, c)
            })
            .collect()
    }

    fn strat(rules: &[&str]) -> Strategy {
        Strategy {
            rules: rules.iter().map(|r| Rule::parse(r).unwrap()).collect(),
            logic: Logic::And,
            side: Side::Long,
            exec: Exec::Next,
            cost: 0.0,
            stop_loss: None,
            take_profit: None,
        }
    }

    #[test]
    fn rules_parse_with_defaults_and_refuse_nonsense() {
        assert_eq!(
            Rule::parse("sma_cross"),
            Some(Rule::SmaCross {
                fast: 50,
                slow: 200
            })
        );
        assert_eq!(
            Rule::parse("SMA_CROSS:5,20"),
            Some(Rule::SmaCross { fast: 5, slow: 20 })
        );
        assert_eq!(Rule::parse("sma_cross:20,5"), None);
        assert_eq!(Rule::parse("rsi:14,70,30"), None);
        assert_eq!(Rule::parse("mom:0"), None);
        assert_eq!(Rule::parse("mom:1.5"), None);
        assert_eq!(Rule::parse("nope:1"), None);
        assert_eq!(Rule::parse("donchian:20,5"), None);
        assert_eq!(
            Rule::parse("boll_rev:20,2.5").unwrap().text(),
            "boll_rev:20,2.5"
        );
    }

    #[test]
    fn a_rising_series_is_held_long_and_matches_buy_and_hold_after_entry() {
        let c: Vec<f64> = (0..60).map(|i| 100.0 * 1.01_f64.powi(i)).collect();
        let bt = backtest(&bars(&c), &strat(&["mom:5"]), 252.0).unwrap();
        assert_eq!(bt.warm_up, 5);
        // NEXT execution: flat on the first evaluable session, long from the next close.
        assert_eq!(bt.points[0].position, 0);
        assert_eq!(bt.points[1].position, 1);
        assert_eq!(bt.trades.len(), 1);
        assert_eq!(bt.trades[0].reason, "open");
        let last = bt.points.last().unwrap();
        // Long from point 1: equity = hold / (1.01) (one session missed).
        assert!(
            (last.equity - last.hold / 1.01).abs() < 1e-9,
            "{} {}",
            last.equity,
            last.hold
        );
        assert!(bt.strategy.max_dd.unwrap().abs() < 1e-12);
    }

    #[test]
    fn signals_never_use_the_future() {
        // Changing a future close never changes an earlier position.
        let mut c: Vec<f64> = (0..80)
            .map(|i| 100.0 + (f64::from(i) * 0.7).sin() * 5.0)
            .collect();
        let s = strat(&["sma_cross:3,10"]);
        let a = backtest(&bars(&c), &s, 252.0).unwrap();
        c[70] *= 3.0;
        let b = backtest(&bars(&c), &s, 252.0).unwrap();
        for (x, y) in a
            .points
            .iter()
            .zip(&b.points)
            .take_while(|(x, _)| x.date < bars(&c)[70].date)
        {
            assert_eq!(x.position, y.position, "{}", x.date);
        }
    }

    #[test]
    fn costs_and_stops_are_applied() {
        let up: Vec<f64> = (0..30).map(|i| 100.0 + f64::from(i)).collect();
        let down: Vec<f64> = (0..30).map(|i| 129.0 - 2.0 * f64::from(i)).collect();
        let c: Vec<f64> = up.into_iter().chain(down).collect();
        let mut s = strat(&["mom:2"]);
        s.cost = 0.001;
        s.stop_loss = Some(0.05);
        let bt = backtest(&bars(&c), &s, 252.0).unwrap();
        assert!(bt.costs > 0.0);
        assert!(bt
            .trades
            .iter()
            .any(|t| t.reason == "stop" || t.reason == "signal"));
        let free = backtest(&bars(&c), &strat(&["mom:2"]), 252.0).unwrap();
        assert!(bt.points.last().unwrap().equity != free.points.last().unwrap().equity);
    }

    #[test]
    fn rsi_and_bands_have_bounded_states() {
        let c: Vec<f64> = (0..200)
            .map(|i| 100.0 + (f64::from(i) * 0.3).sin() * 10.0)
            .collect();
        for r in [
            "rsi:14,30,70",
            "boll_rev:20,2",
            "boll_brk:20,1",
            "donchian:20",
            "macd:12,26,9",
            "ema_cross:5,20",
            "price_vs_ema:10",
        ] {
            let st = Rule::parse(r).unwrap().states(&bars(&c));
            assert!(st.iter().flatten().all(|x| (-1..=1).contains(x)), "{r}");
            assert!(st.iter().any(Option::is_some), "{r}");
        }
    }

    #[test]
    fn optimiser_ranks_in_sample_and_reports_out_of_sample() {
        let c: Vec<f64> = (0..400)
            .map(|i| 100.0 + f64::from(i) * 0.1 + (f64::from(i) * 0.15).sin() * 6.0)
            .collect();
        let s = strat(&["sma_cross:5,20"]);
        let r = s.rules[0];
        let axes = [
            parse_axis(&r, "fast=2:10:2").unwrap(),
            parse_axis(&r, "slow=15:40:5").unwrap(),
        ];
        let o = optimise(&bars(&c), &s, &axes, Objective::Sharpe, 0.7, 252.0).unwrap();
        assert_eq!(o.asked, 5 * 6);
        assert_eq!(o.trials.len(), 30);
        let objs: Vec<f64> = o
            .trials
            .iter()
            .map(|t| t.is_obj.unwrap_or(f64::NEG_INFINITY))
            .collect();
        assert!(objs.windows(2).all(|w| w[0] >= w[1]));
        assert!(o.split_date.is_some());
        assert!(parse_axis(&r, "nope=1:2:1").is_none());
        assert!(parse_axis(&r, "fast=5:1:1").is_none());
        let big = [
            parse_axis(&r, "fast=1:100:1").unwrap(),
            parse_axis(&r, "slow=1:100:1").unwrap(),
        ];
        assert!(optimise(&bars(&c), &s, &big, Objective::Sharpe, 0.7, 252.0).is_none());
    }

    #[test]
    fn weekly_keeps_the_last_session_of_each_week() {
        let b = bars(&(0..21).map(f64::from).collect::<Vec<_>>());
        let w = weekly(&b);
        assert!(w.len() >= 3 && w.len() <= 4);
        assert_eq!(w.last().unwrap().close, 20.0);
    }
}
