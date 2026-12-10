//! `TSCR`: technical screen of a list (PersonalBB `techscreen.py` / `techind.py`).
//!
//! Conditions are tokens `CODE:params` (trailing parameters default) or presets
//! (`MA200`, `BRK52`, `RSI`, `VOLX`, …). Each is evaluated over the last `within` bars,
//! newest first: the first hit wins and reports its date and whether its state still
//! holds on the as-of bar. Conditions combine with three-valued (Kleene) AND / OR.

use arrow_array::RecordBatch;
use arrow_schema::ArrowError;
use jiff::civil::Date;

use crate::charts::{nums, table, DayBar};
use crate::quant::{ints, strs};

/// A price line.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Line {
    Close,
    Sma(usize),
    Ema(usize),
}

impl Line {
    fn parse(s: &str) -> Result<Self, String> {
        let s = s.trim().to_ascii_uppercase();
        if s == "CLOSE" {
            return Ok(Self::Close);
        }
        let (kind, n) = if let Some(n) = s.strip_prefix("SMA") {
            (0, n)
        } else if let Some(n) = s.strip_prefix("EMA") {
            (1, n)
        } else {
            return Err(format!("unknown line {s}"));
        };
        let n: usize = n
            .parse()
            .ok()
            .filter(|n| (2..=400).contains(n))
            .ok_or_else(|| format!("{s}: period 2..400"))?;
        Ok(if kind == 0 {
            Self::Sma(n)
        } else {
            Self::Ema(n)
        })
    }
    fn first(self) -> usize {
        match self {
            Self::Close => 0,
            Self::Sma(n) | Self::Ema(n) => n - 1,
        }
    }
    fn code(self) -> String {
        match self {
            Self::Close => "CLOSE".into(),
            Self::Sma(n) => format!("SMA{n}"),
            Self::Ema(n) => format!("EMA{n}"),
        }
    }
}

/// A screen condition.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Cond {
    /// `XA` (up) / `XB`.
    Cross {
        up: bool,
        a: Line,
        b: Line,
        within: usize,
    },
    /// `ABOVE` / `BELOW` on the as-of bar.
    Rel { above: bool, a: Line, b: Line },
    /// `HIGH` / `LOW` over `n` bars (basis: the bar's high/low instead of the close).
    Extreme {
        high: bool,
        n: usize,
        hl: bool,
        within: usize,
    },
    /// `RSIUP` / `RSIDN`.
    Rsi {
        up: bool,
        n: usize,
        level: f64,
        within: usize,
    },
    /// `VOL`: volume ≥ x · its prior `n`-bar average.
    Vol { n: usize, x: f64, within: usize },
    /// `VOLZ`: volume z-score against the prior `n` bars ≥ x.
    VolZ { n: usize, x: f64, within: usize },
    /// `GAPUP` / `GAPDN` of at least `pct` %.
    Gap { up: bool, pct: f64, within: usize },
}

/// Expands a preset name.
#[must_use]
pub fn preset(token: &str) -> Option<&'static str> {
    Some(match token.to_ascii_uppercase().as_str() {
        "MA200" => "XA:CLOSE:SMA200:5",
        "BRK52" => "HIGH:252:CLOSE:1",
        "RSI" => "RSIUP:14:30:5",
        "VOLX" => "VOL:20:2:1",
        "BRK20" => "HIGH:20:CLOSE:1",
        "GOLDEN" => "XA:SMA50:SMA200:10",
        "DEATH" => "XB:SMA50:SMA200:10",
        "MA200DN" => "XB:CLOSE:SMA200:5",
        "LOW52" => "LOW:252:CLOSE:1",
        "RSIOB" => "RSIDN:14:70:5",
        "ABOVE200" => "ABOVE:CLOSE:SMA200",
        "GAP" => "GAPUP:2:1",
        _ => return None,
    })
}

/// Default conditions.
pub const DEFAULT_CONDS: [&str; 4] = ["MA200", "BRK52", "RSI", "VOLX"];
/// Most conditions.
pub const MAX_CONDS: usize = 8;

fn num<T: std::str::FromStr + PartialOrd + Copy>(
    p: &[&str],
    i: usize,
    default: T,
    lo: T,
    hi: T,
    what: &str,
) -> Result<T, String> {
    match p.get(i).map(|s| s.trim()).filter(|s| !s.is_empty()) {
        None => Ok(default),
        Some(s) => s
            .parse::<T>()
            .ok()
            .filter(|v| *v >= lo && *v <= hi)
            .ok_or_else(|| format!("{what} out of range")),
    }
}

impl Cond {
    /// Parses a token or preset.
    ///
    /// # Errors
    /// A message naming the bad part.
    pub fn parse(token: &str) -> Result<Self, String> {
        let t = preset(token).map_or_else(|| token.trim().to_ascii_uppercase(), str::to_owned);
        let mut parts: Vec<&str> = t.split(':').collect();
        let code = parts.remove(0);
        let p = parts;
        Ok(match code {
            "XA" | "XB" => {
                // `XA:SMA200` = `XA:CLOSE:SMA200`.
                let (a, b, w) = if p.len() == 1 || (p.len() == 2 && p[1].parse::<usize>().is_ok()) {
                    (
                        Line::Close,
                        Line::parse(p.first().copied().unwrap_or("SMA200"))?,
                        1,
                    )
                } else {
                    (
                        Line::parse(p.first().copied().unwrap_or("CLOSE"))?,
                        Line::parse(p.get(1).copied().unwrap_or("SMA200"))?,
                        2,
                    )
                };
                if a == b {
                    return Err("the two lines are the same".into());
                }
                Self::Cross {
                    up: code == "XA",
                    a,
                    b,
                    within: num(&p, w, 1, 1, 60, "within")?,
                }
            }
            "ABOVE" | "BELOW" => {
                let (a, b) = if p.len() == 1 {
                    (Line::Close, Line::parse(p[0])?)
                } else {
                    (
                        Line::parse(p.first().copied().unwrap_or("CLOSE"))?,
                        Line::parse(p.get(1).copied().unwrap_or("SMA200"))?,
                    )
                };
                if a == b {
                    return Err("the two lines are the same".into());
                }
                Self::Rel {
                    above: code == "ABOVE",
                    a,
                    b,
                }
            }
            "HIGH" | "LOW" => {
                let basis = p.get(1).map_or("CLOSE", |s| s.trim());
                let hl = match (code, basis) {
                    (_, "CLOSE" | "") => false,
                    ("HIGH", "HIGH") | ("LOW", "LOW") => true,
                    _ => return Err("basis CLOSE, HIGH or LOW".into()),
                };
                Self::Extreme {
                    high: code == "HIGH",
                    n: num(&p, 0, 252, 5, 1000, "n")?,
                    hl,
                    within: num(&p, 2, 1, 1, 60, "within")?,
                }
            }
            "RSIUP" | "RSIDN" => Self::Rsi {
                up: code == "RSIUP",
                n: num(&p, 0, 14, 2, 100, "n")?,
                level: num(
                    &p,
                    1,
                    if code == "RSIUP" { 30.0 } else { 70.0 },
                    1.0,
                    99.0,
                    "level",
                )?,
                within: num(&p, 2, 5, 1, 60, "within")?,
            },
            "VOL" => Self::Vol {
                n: num(&p, 0, 20, 5, 250, "n")?,
                x: num(&p, 1, 2.0, 1.0, 100.0, "x")?,
                within: num(&p, 2, 1, 1, 60, "within")?,
            },
            "VOLZ" => Self::VolZ {
                n: num(&p, 0, 20, 5, 250, "n")?,
                x: num(&p, 1, 2.0, 0.5, 20.0, "x")?,
                within: num(&p, 2, 1, 1, 60, "within")?,
            },
            "GAPUP" | "GAPDN" => Self::Gap {
                up: code == "GAPUP",
                pct: num(&p, 0, 2.0, 0.1, 50.0, "pct")?,
                within: num(&p, 1, 1, 1, 60, "within")?,
            },
            _ => return Err(format!("unknown condition {code}")),
        })
    }

    /// Canonical id (all parameters spelled out).
    #[must_use]
    pub fn id(&self) -> String {
        match *self {
            Self::Cross { up, a, b, within } => {
                format!(
                    "{}:{}:{}:{within}",
                    if up { "XA" } else { "XB" },
                    a.code(),
                    b.code()
                )
            }
            Self::Rel { above, a, b } => {
                format!(
                    "{}:{}:{}",
                    if above { "ABOVE" } else { "BELOW" },
                    a.code(),
                    b.code()
                )
            }
            Self::Extreme {
                high,
                n,
                hl,
                within,
            } => {
                let basis = match (hl, high) {
                    (false, _) => "CLOSE",
                    (true, true) => "HIGH",
                    (true, false) => "LOW",
                };
                format!("{}:{n}:{basis}:{within}", if high { "HIGH" } else { "LOW" })
            }
            Self::Rsi {
                up,
                n,
                level,
                within,
            } => {
                format!(
                    "{}:{n}:{level}:{within}",
                    if up { "RSIUP" } else { "RSIDN" }
                )
            }
            Self::Vol { n, x, within } => format!("VOL:{n}:{x}:{within}"),
            Self::VolZ { n, x, within } => format!("VOLZ:{n}:{x}:{within}"),
            Self::Gap { up, pct, within } => {
                format!("{}:{pct}:{within}", if up { "GAPUP" } else { "GAPDN" })
            }
        }
    }

    fn within(&self) -> usize {
        match *self {
            Self::Rel { .. } => 1,
            Self::Cross { within, .. }
            | Self::Extreme { within, .. }
            | Self::Rsi { within, .. }
            | Self::Vol { within, .. }
            | Self::VolZ { within, .. }
            | Self::Gap { within, .. } => within,
        }
    }

    /// Bars of history the condition needs.
    #[must_use]
    pub fn need(&self) -> usize {
        let k = self.within();
        match *self {
            Self::Cross { a, b, .. } => a.first().max(b.first()) + 1 + k,
            Self::Rel { a, b, .. } => a.first().max(b.first()) + 1,
            Self::Extreme { n, .. } => n + k - 1,
            Self::Rsi { n, .. } => n + 1 + k,
            Self::Vol { n, .. } | Self::VolZ { n, .. } => n + k,
            Self::Gap { .. } => 1 + k,
        }
    }

    /// The rule in words.
    #[must_use]
    pub fn rule(&self) -> String {
        match *self {
            Self::Cross { up, a, b, within } => format!(
                "{} crosses {} {} within {within} bar(s)",
                a.code(),
                if up { "above" } else { "below" },
                b.code()
            ),
            Self::Rel { above, a, b } => format!(
                "{} {} {} on the last bar",
                a.code(),
                if above { "above" } else { "below" },
                b.code()
            ),
            Self::Extreme {
                high,
                n,
                hl,
                within,
            } => format!(
                "{} {} a new {n}-bar {} within {within} bar(s)",
                if hl {
                    if high {
                        "high"
                    } else {
                        "low"
                    }
                } else {
                    "close"
                },
                "makes",
                if high { "high" } else { "low" }
            ),
            Self::Rsi {
                up,
                n,
                level,
                within,
            } => format!(
                "RSI({n}) crosses {} {level} within {within} bar(s)",
                if up { "up through" } else { "down through" }
            ),
            Self::Vol { n, x, within } => {
                format!("volume ≥ {x}× its prior {n}-bar average within {within} bar(s)")
            }
            Self::VolZ { n, x, within } => {
                format!("volume z-score vs prior {n} bars ≥ {x} within {within} bar(s)")
            }
            Self::Gap { up, pct, within } => format!(
                "opening gap {} {pct}% within {within} bar(s)",
                if up { "≥ +" } else { "≤ −" }
            ),
        }
    }
}

/// Simple moving average.
#[must_use]
pub fn sma(x: &[f64], n: usize) -> Vec<Option<f64>> {
    let mut out = vec![None; x.len()];
    let mut s = 0.0;
    for i in 0..x.len() {
        s += x[i];
        if i >= n {
            s -= x[i - n];
        }
        if i + 1 >= n {
            out[i] = Some(s / n as f64);
        }
    }
    out
}

/// Exponential moving average (`k = 2/(n+1)`), seeded with the first `n`-value SMA.
#[must_use]
pub fn ema(x: &[f64], n: usize) -> Vec<Option<f64>> {
    let mut out = vec![None; x.len()];
    if x.len() < n {
        return out;
    }
    let k = 2.0 / (n as f64 + 1.0);
    let mut e = x[..n].iter().sum::<f64>() / n as f64;
    out[n - 1] = Some(e);
    for i in n..x.len() {
        e = x[i] * k + e * (1.0 - k);
        out[i] = Some(e);
    }
    out
}

/// Wilder RSI (first value at index `n`).
#[must_use]
pub fn rsi(x: &[f64], n: usize) -> Vec<Option<f64>> {
    let mut out = vec![None; x.len()];
    if x.len() <= n {
        return out;
    }
    let ch: Vec<f64> = x.windows(2).map(|w| w[1] - w[0]).collect();
    let mut g = ch[..n].iter().map(|c| c.max(0.0)).sum::<f64>() / n as f64;
    let mut l = ch[..n].iter().map(|c| (-c).max(0.0)).sum::<f64>() / n as f64;
    let val = |g: f64, l: f64| {
        if l == 0.0 {
            if g == 0.0 {
                50.0
            } else {
                100.0
            }
        } else {
            100.0 - 100.0 / (1.0 + g / l)
        }
    };
    out[n] = Some(val(g, l));
    for i in n..ch.len() {
        g = (g * (n as f64 - 1.0) + ch[i].max(0.0)) / n as f64;
        l = (l * (n as f64 - 1.0) + (-ch[i]).max(0.0)) / n as f64;
        out[i + 1] = Some(val(g, l));
    }
    out
}

fn r9(v: f64) -> f64 {
    (v * 1e9).round() / 1e9
}

/// One condition's reading on a security.
#[derive(Debug, Clone, PartialEq)]
pub struct CondHit {
    /// `None` = undecidable (reason in `info`).
    pub matched: Option<bool>,
    pub date: Option<Date>,
    /// Whether the event's state still holds on the as-of bar.
    pub holds: Option<bool>,
    pub info: String,
}

fn line_vals(c: &[f64], l: Line) -> Vec<Option<f64>> {
    match l {
        Line::Close => c.iter().map(|v| Some(*v)).collect(),
        Line::Sma(n) => sma(c, n),
        Line::Ema(n) => ema(c, n),
    }
}

type Hit<'a> = Box<dyn Fn(usize) -> Option<bool> + 'a>;

/// Evaluates `cond` on `bars` (ascending, the last = the as-of bar).
#[must_use]
pub fn evaluate(cond: &Cond, bars: &[DayBar]) -> CondHit {
    let n = bars.len();
    let need = cond.need();
    if n < need {
        return CondHit {
            matched: None,
            date: None,
            holds: None,
            info: format!("insufficient history: {n}/{need}"),
        };
    }
    let c: Vec<f64> = bars.iter().map(|b| b.close).collect();
    let last = n - 1;
    let k = cond.within();
    let fmt = |v: Option<f64>| v.map_or_else(|| "—".to_owned(), |x| format!("{x:.2}"));
    // `hit(i)`: Some(true/false) or None when undecidable; `state()`: holds now.
    let (hit, holds, info): (Hit<'_>, Option<bool>, String) = match *cond {
        Cond::Cross { up, a, b, .. } => {
            let (va, vb) = (line_vals(&c, a), line_vals(&c, b));
            let info = format!(
                "{} {} / {} {}",
                a.code(),
                fmt(va[last]),
                b.code(),
                fmt(vb[last])
            );
            let holds = va[last]
                .zip(vb[last])
                .map(|(x, y)| if up { x > y } else { x < y });
            (
                Box::new(move |i| {
                    let (a0, b0, a1, b1) = (va[i - 1]?, vb[i - 1]?, va[i]?, vb[i]?);
                    Some(if up {
                        a0 <= b0 && a1 > b1
                    } else {
                        a0 >= b0 && a1 < b1
                    })
                }),
                holds,
                info,
            )
        }
        Cond::Rel { above, a, b } => {
            let (va, vb) = (line_vals(&c, a), line_vals(&c, b));
            let info = format!(
                "{} {} / {} {}",
                a.code(),
                fmt(va[last]),
                b.code(),
                fmt(vb[last])
            );
            (
                Box::new(move |i| {
                    let (x, y) = (va[i]?, vb[i]?);
                    Some(if above { x > y } else { x < y })
                }),
                None,
                info,
            )
        }
        Cond::Extreme { high, n: w, hl, .. } => {
            let basis: Vec<f64> = bars
                .iter()
                .map(|b| match (hl, high) {
                    (false, _) => b.close,
                    (true, true) => b.high,
                    (true, false) => b.low,
                })
                .collect();
            let prior = move |basis: &[f64], i: usize| -> Option<f64> {
                let lo = (i + 1).checked_sub(w)?;
                let win = &basis[lo..i];
                if high {
                    win.iter().copied().reduce(f64::max)
                } else {
                    win.iter().copied().reduce(f64::min)
                }
            };
            let info = format!(
                "last {} / prior {} {}",
                fmt(Some(basis[last])),
                if high { "max" } else { "min" },
                fmt(prior(&basis, last))
            );
            (
                Box::new(move |i| {
                    let p = prior(&basis, i)?;
                    Some(if high { basis[i] > p } else { basis[i] < p })
                }),
                None,
                info,
            )
        }
        Cond::Rsi {
            up, n: w, level, ..
        } => {
            let r: Vec<Option<f64>> = rsi(&c, w).into_iter().map(|v| v.map(r9)).collect();
            let info = format!("RSI {}", fmt(r[last]));
            let holds = r[last].map(|v| if up { v >= level } else { v <= level });
            (
                Box::new(move |i| {
                    let (p, q) = (r[i - 1]?, r[i]?);
                    Some(if up {
                        p < level && level <= q
                    } else {
                        p > level && level >= q
                    })
                }),
                holds,
                info,
            )
        }
        Cond::Vol { n: w, x, .. } | Cond::VolZ { n: w, x, .. } => {
            let z = matches!(cond, Cond::VolZ { .. });
            let v: Vec<f64> = bars.iter().map(|b| b.volume).collect();
            let avg = sma(&v, w);
            let sdv: Vec<Option<f64>> = (0..n)
                .map(|i| {
                    let lo = (i + 1).checked_sub(w)?;
                    let m = avg[i]?;
                    Some((v[lo..=i].iter().map(|x| (x - m).powi(2)).sum::<f64>() / w as f64).sqrt())
                })
                .collect();
            let stat = move |i: usize| -> Option<f64> {
                let m = avg[i.checked_sub(1)?]?;
                if v[i].is_nan() || m.is_nan() || v[i] <= 0.0 || m <= 0.0 {
                    return None;
                }
                if z {
                    let s = sdv[i - 1]?;
                    (s > 0.0).then(|| r9((v[i] - m) / s))
                } else {
                    Some(r9(v[i] / m))
                }
            };
            let info = format!("{} {}", if z { "z" } else { "×avg" }, fmt(stat(last)));
            (Box::new(move |i| stat(i).map(|s| s >= x)), None, info)
        }
        Cond::Gap { up, pct, .. } => {
            let gap = move |i: usize| -> Option<f64> {
                let pc = c[i.checked_sub(1)?];
                let o = bars[i].open;
                (pc > 0.0 && o > 0.0).then(|| r9((o / pc - 1.0) * 100.0))
            };
            let info = format!("gap {}%", fmt(gap(last)));
            (
                Box::new(move |i| gap(i).map(|g| if up { g >= pct } else { g <= -pct })),
                None,
                info,
            )
        }
    };
    let mut undecided = false;
    for back in 0..k {
        let i = last - back;
        match hit(i) {
            Some(true) => {
                return CondHit {
                    matched: Some(true),
                    date: Some(bars[i].date),
                    holds,
                    info,
                }
            }
            Some(false) => {}
            None => undecided = true,
        }
    }
    CondHit {
        matched: (!undecided).then_some(false),
        date: None,
        holds,
        info: if undecided {
            format!("{info} · missing inputs")
        } else {
            info
        },
    }
}

/// One screened security.
#[derive(Debug, Clone, PartialEq)]
pub struct TscrRow {
    pub key: String,
    pub signal: Option<bool>,
    pub event: Option<Date>,
    pub bar: Option<Date>,
    pub close: Option<f64>,
    pub hits: Vec<CondHit>,
    pub stale: bool,
    pub partial: bool,
    pub reverted: bool,
}

/// Screens `universe` (key, bars cut at the as-of date) with `conds`, `and` = AND logic.
/// `session` is the newest bar date shared by at least a fifth of the names.
#[must_use]
pub fn screen(
    universe: &[(String, Vec<DayBar>)],
    conds: &[Cond],
    and: bool,
) -> (Vec<TscrRow>, Option<Date>) {
    let mut lasts: Vec<Date> = universe
        .iter()
        .filter_map(|(_, b)| b.last().map(|x| x.date))
        .collect();
    lasts.sort();
    let need = (lasts.len() / 5).max(1);
    let session = lasts
        .iter()
        .rev()
        .copied()
        .find(|d| lasts.iter().filter(|x| *x >= d).count() >= need);
    let mut rows: Vec<TscrRow> = universe
        .iter()
        .map(|(key, bars)| {
            let hits: Vec<CondHit> = conds.iter().map(|c| evaluate(c, bars)).collect();
            let vals: Vec<Option<bool>> = hits.iter().map(|h| h.matched).collect();
            let signal = if and {
                if vals.contains(&Some(false)) {
                    Some(false)
                } else if vals.iter().all(|v| *v == Some(true)) {
                    Some(true)
                } else {
                    None
                }
            } else if vals.contains(&Some(true)) {
                Some(true)
            } else if vals.iter().all(|v| *v == Some(false)) {
                Some(false)
            } else {
                None
            };
            let bar = bars.last().map(|b| b.date);
            TscrRow {
                key: key.clone(),
                signal,
                event: hits.iter().filter_map(|h| h.date).max().or(bar),
                bar,
                close: bars.last().map(|b| b.close),
                partial: vals.contains(&None),
                reverted: hits
                    .iter()
                    .any(|h| h.matched == Some(true) && h.holds == Some(false)),
                stale: session.is_some_and(|s| bar.is_some_and(|b| b < s)),
                hits,
            }
        })
        .collect();
    let rank = |s: Option<bool>| match s {
        Some(true) => 0,
        None => 1,
        Some(false) => 2,
    };
    rows.sort_by(|a, b| {
        rank(a.signal)
            .cmp(&rank(b.signal))
            .then(b.event.cmp(&a.event))
            .then(a.key.cmp(&b.key))
    });
    (rows, session)
}

/// `tscr.scan`: `key`, `signal` (1/0/null), `event`, `bar`, `close`, `flags`, then per
/// condition `c<i>` (`Y`/`N`/null), `c<i>_date`, `c<i>_info`.
///
/// # Errors
/// [`ArrowError`] on a schema mismatch (a bug).
pub fn tscr_batch(rows: &[TscrRow], n_conds: usize) -> Result<RecordBatch, ArrowError> {
    let names: Vec<(String, String, String)> = (1..=n_conds)
        .map(|i| (format!("c{i}"), format!("c{i}_date"), format!("c{i}_info")))
        .collect();
    let mut cols = vec![
        ("key", strs(rows, |r| Some(r.key.clone()))),
        ("signal", ints(rows, |r| r.signal.map(i64::from))),
        ("event", strs(rows, |r| r.event.map(|d| d.to_string()))),
        ("bar", strs(rows, |r| r.bar.map(|d| d.to_string()))),
        ("close", nums(rows, |r| r.close)),
        (
            "flags",
            strs(rows, |r| {
                let f: Vec<&str> = [
                    (r.partial, "partial"),
                    (r.stale, "stale"),
                    (r.reverted, "reverted"),
                ]
                .iter()
                .filter(|x| x.0)
                .map(|x| x.1)
                .collect();
                Some(f.join(" "))
            }),
        ),
    ];
    for (i, (a, b, c)) in names.iter().enumerate() {
        cols.push((
            a.as_str(),
            strs(rows, move |r| {
                r.hits[i]
                    .matched
                    .map(|m| if m { "Y" } else { "N" }.to_owned())
            }),
        ));
        cols.push((
            b.as_str(),
            strs(rows, move |r| r.hits[i].date.map(|d| d.to_string())),
        ));
        cols.push((
            c.as_str(),
            strs(rows, move |r| Some(r.hits[i].info.clone())),
        ));
    }
    table(cols)
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;
    use jiff::ToSpan;

    fn bars(closes: &[f64]) -> Vec<DayBar> {
        let mut d = Date::constant(2024, 1, 1);
        closes
            .iter()
            .map(|&c| {
                d = d.checked_add(1.day()).unwrap();
                DayBar {
                    date: d,
                    open: c,
                    high: c * 1.01,
                    low: c * 0.99,
                    close: c,
                    volume: 1000.0,
                }
            })
            .collect()
    }

    #[test]
    fn indicators_match_hand_values() {
        let x = [1.0, 2.0, 3.0, 4.0, 5.0];
        assert_eq!(sma(&x, 3)[2], Some(2.0));
        assert_eq!(ema(&x, 3)[3], Some(3.0));
        let r = rsi(&[1.0, 2.0, 3.0, 2.0], 2);
        assert_eq!(r[2], Some(100.0));
        assert!((r[3].unwrap() - 50.0).abs() < 1e-9);
    }

    #[test]
    fn parse_presets_and_bounds() {
        assert_eq!(Cond::parse("MA200").unwrap().id(), "XA:CLOSE:SMA200:5");
        assert_eq!(Cond::parse("XA:SMA200").unwrap().id(), "XA:CLOSE:SMA200:1");
        assert_eq!(Cond::parse("HIGH:20").unwrap().id(), "HIGH:20:CLOSE:1");
        assert!(Cond::parse("XA:SMA50:SMA50").is_err());
        assert!(Cond::parse("VOL:2").is_err());
        assert!(Cond::parse("NOPE").is_err());
    }

    #[test]
    fn breakout_cross_and_kleene_logic() {
        // 300 flat bars then a jump: a new 252-bar high and a cross above the SMA200.
        let mut c = vec![100.0; 300];
        c.push(110.0);
        let b = bars(&c);
        let brk = evaluate(&Cond::parse("BRK52").unwrap(), &b);
        assert_eq!(brk.matched, Some(true));
        assert_eq!(brk.date, b.last().map(|x| x.date));
        let x = evaluate(&Cond::parse("MA200").unwrap(), &b);
        assert_eq!(x.matched, Some(true));
        assert_eq!(x.holds, Some(true));
        let short = bars(&c[..50]);
        let u = vec![
            ("A".to_owned(), b.clone()),
            ("B".to_owned(), short),
            ("C".to_owned(), bars(&vec![100.0; 301])),
        ];
        let conds = [
            Cond::parse("BRK52").unwrap(),
            Cond::parse("ABOVE200").unwrap(),
        ];
        let (rows, session) = screen(&u, &conds, true);
        assert_eq!(rows[0].key, "A");
        assert_eq!(rows[0].signal, Some(true));
        let b_row = rows.iter().find(|r| r.key == "B").unwrap();
        assert_eq!(b_row.signal, None);
        assert!(b_row.partial && b_row.stale);
        assert_eq!(
            rows.iter().find(|r| r.key == "C").unwrap().signal,
            Some(false)
        );
        assert_eq!(session, b.last().map(|x| x.date));
        assert_eq!(tscr_batch(&rows, 2).unwrap().num_columns(), 12);
    }
}
