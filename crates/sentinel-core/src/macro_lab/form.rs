//! `FORM`: the macro formula workbench (PersonalBB `CALC`, renamed): arithmetic and
//! transformations over macro series, parsed and evaluated here (never in the UI, never
//! with an `eval`).
//!
//! ```text
//! expr  := term (("+" | "-") term)*
//! term  := unary (("*" | "/") unary)*
//! unary := "-" unary | power
//! power := atom ("^" unary)?
//! atom  := NUMBER | SERIES | NAME "(" expr ("," NUMBER)* ")" | "(" expr ")"
//! ```
//!
//! `SERIES` is `<SOURCE>:<CODE>`: `FRED:DGS10` (FRED/ALFRED) or `SGS:433` (BCB SGS).
//! Functions: `YOY(x)` % change on a year earlier; `MOM(x)` % change on the previous
//! observation; `DIFF(x[, n])`; `LAG(x[, n])`; `MA(x, n)`; `ACC(x, n)` compounds `n`
//! periodic % rates (12 monthly IPCA → 12-month IPCA); `ANN(x[, n])` annualises a
//! periodic % rate (`n` periods per year, default by frequency); `LOG(x)`;
//! `REBASE(x)` = 100 at the first point.
//!
//! Binary operations align the operands on common dates. When the frequencies differ the
//! higher-frequency operand is first reduced to the lower one (last observation of each
//! period, dated the first day of the period), so `SGS:432 - SGS:13522` compares the
//! month-end Selic target with the monthly 12-month IPCA.

use std::collections::BTreeMap;

use super::{period_start, yoy, Freq, Series};

/// Longest formula.
pub const MAX_FORMULA_LEN: usize = 200;
/// Most series one formula reads.
pub const MAX_FORMULA_SERIES: usize = 8;

/// A reduction over a trailing window of observations.
type WindowFn<'a> = dyn Fn(&[(jiff::civil::Date, f64)]) -> f64 + 'a;
const MAX_DEPTH: usize = 32;

/// A formula error (the text never echoes more than 12 characters of the input).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FormError(pub String);

impl std::fmt::Display for FormError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

fn err(msg: impl Into<String>) -> FormError {
    FormError(msg.into())
}

/// A series reference.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum SeriesRef {
    /// FRED/ALFRED series id (upper case).
    Fred(String),
    /// BCB SGS code.
    Sgs(u32),
}

impl SeriesRef {
    /// Canonical text (`FRED:DGS10`, `SGS:433`).
    #[must_use]
    pub fn text(&self) -> String {
        match self {
            Self::Fred(id) => format!("FRED:{id}"),
            Self::Sgs(code) => format!("SGS:{code}"),
        }
    }

    fn parse(text: &str) -> Result<Self, FormError> {
        let (src, code) = text
            .split_once(':')
            .ok_or_else(|| err("series must be SOURCE:CODE"))?;
        match src.to_ascii_uppercase().as_str() {
            "FRED"
                if !code.is_empty()
                    && code.len() <= 32
                    && code.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_') =>
            {
                Ok(Self::Fred(code.to_ascii_uppercase()))
            }
            "SGS" => code
                .parse::<u32>()
                .ok()
                .filter(|c| *c > 0)
                .map(Self::Sgs)
                .ok_or_else(|| err("SGS code must be a number")),
            _ => Err(err("unknown source (use FRED: or SGS:)")),
        }
    }
}

/// A function.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Func {
    Yoy,
    Mom,
    Diff,
    Lag,
    Ma,
    Acc,
    Ann,
    Log,
    Rebase,
}

impl Func {
    fn parse(name: &str) -> Option<Self> {
        Some(match name.to_ascii_uppercase().as_str() {
            "YOY" => Self::Yoy,
            "MOM" => Self::Mom,
            "DIFF" => Self::Diff,
            "LAG" => Self::Lag,
            "MA" => Self::Ma,
            "ACC" => Self::Acc,
            "ANN" => Self::Ann,
            "LOG" => Self::Log,
            "REBASE" => Self::Rebase,
            _ => return None,
        })
    }
}

/// The parsed formula.
#[derive(Debug, Clone, PartialEq)]
pub enum Expr {
    Num(f64),
    Series(SeriesRef),
    Neg(Box<Expr>),
    Bin(char, Box<Expr>, Box<Expr>),
    Call(Func, Box<Expr>, Vec<f64>),
}

impl Expr {
    /// Every series the formula reads (sorted, unique).
    #[must_use]
    pub fn series(&self) -> Vec<SeriesRef> {
        fn walk(e: &Expr, out: &mut Vec<SeriesRef>) {
            match e {
                Expr::Num(_) => {}
                Expr::Series(s) => out.push(s.clone()),
                Expr::Neg(a) | Expr::Call(_, a, _) => walk(a, out),
                Expr::Bin(_, a, b) => {
                    walk(a, out);
                    walk(b, out);
                }
            }
        }
        let mut out = Vec::new();
        walk(self, &mut out);
        out.sort();
        out.dedup();
        out
    }
}

#[derive(Debug, Clone, PartialEq)]
enum Tok {
    Num(f64),
    Id(String),
    Name(String),
    Op(char),
}

fn near(text: &str, pos: usize) -> String {
    text.get(pos..).unwrap_or("").chars().take(12).collect()
}

fn tokenize(text: &str) -> Result<Vec<Tok>, FormError> {
    let b: Vec<char> = text.chars().collect();
    let mut out = Vec::new();
    let mut i = 0;
    while let Some(&c) = b.get(i) {
        if c.is_whitespace() {
            i += 1;
        } else if c.is_ascii_digit() {
            let start = i;
            while b.get(i).is_some_and(|c| c.is_ascii_digit() || *c == '.') {
                i += 1;
            }
            let s: String = b.get(start..i).unwrap_or(&[]).iter().collect();
            out.push(Tok::Num(s.parse().map_err(|_| {
                err(format!("bad number near '{}'", near(text, start)))
            })?));
        } else if c.is_ascii_alphabetic() || c == '_' {
            let start = i;
            while b
                .get(i)
                .is_some_and(|c| c.is_ascii_alphanumeric() || *c == '_')
            {
                i += 1;
            }
            if b.get(i) == Some(&':') {
                i += 1;
                while b
                    .get(i)
                    .is_some_and(|c| c.is_ascii_alphanumeric() || *c == '_' || *c == '.')
                {
                    i += 1;
                }
                out.push(Tok::Id(b.get(start..i).unwrap_or(&[]).iter().collect()));
            } else {
                out.push(Tok::Name(b.get(start..i).unwrap_or(&[]).iter().collect()));
            }
        } else if "+-*/^(),".contains(c) {
            out.push(Tok::Op(c));
            i += 1;
        } else {
            return Err(err(format!("invalid expression near '{}'", near(text, i))));
        }
    }
    Ok(out)
}

struct Parser {
    toks: Vec<Tok>,
    pos: usize,
    depth: usize,
}

impl Parser {
    fn peek(&self) -> Option<&Tok> {
        self.toks.get(self.pos)
    }

    fn next(&mut self) -> Option<Tok> {
        let t = self.toks.get(self.pos).cloned();
        self.pos += 1;
        t
    }

    fn eat(&mut self, op: char) -> bool {
        if self.peek() == Some(&Tok::Op(op)) {
            self.pos += 1;
            true
        } else {
            false
        }
    }

    fn deeper(&mut self) -> Result<(), FormError> {
        self.depth += 1;
        if self.depth > MAX_DEPTH {
            return Err(err("formula nested too deeply"));
        }
        Ok(())
    }

    fn expr(&mut self) -> Result<Expr, FormError> {
        self.deeper()?;
        let mut left = self.term()?;
        loop {
            let op = if self.eat('+') {
                '+'
            } else if self.eat('-') {
                '-'
            } else {
                break;
            };
            left = Expr::Bin(op, Box::new(left), Box::new(self.term()?));
        }
        self.depth -= 1;
        Ok(left)
    }

    fn term(&mut self) -> Result<Expr, FormError> {
        let mut left = self.unary()?;
        loop {
            let op = if self.eat('*') {
                '*'
            } else if self.eat('/') {
                '/'
            } else {
                break;
            };
            left = Expr::Bin(op, Box::new(left), Box::new(self.unary()?));
        }
        Ok(left)
    }

    fn unary(&mut self) -> Result<Expr, FormError> {
        if self.eat('-') {
            self.deeper()?;
            let inner = self.unary()?;
            self.depth -= 1;
            return Ok(Expr::Neg(Box::new(inner)));
        }
        let base = self.atom()?;
        if self.eat('^') {
            self.deeper()?;
            let exp = self.unary()?;
            self.depth -= 1;
            return Ok(Expr::Bin('^', Box::new(base), Box::new(exp)));
        }
        Ok(base)
    }

    fn atom(&mut self) -> Result<Expr, FormError> {
        match self.next() {
            Some(Tok::Num(v)) => Ok(Expr::Num(v)),
            Some(Tok::Id(id)) => Ok(Expr::Series(SeriesRef::parse(&id)?)),
            Some(Tok::Name(name)) => {
                let f = Func::parse(&name).ok_or_else(|| {
                    err(format!(
                        "unknown function '{}'",
                        name.chars().take(12).collect::<String>()
                    ))
                })?;
                if !self.eat('(') {
                    return Err(err("a function needs '('"));
                }
                let arg = self.expr()?;
                let mut nums = Vec::new();
                while self.eat(',') {
                    match self.next() {
                        Some(Tok::Num(v)) => nums.push(v),
                        _ => return Err(err("function options must be numbers")),
                    }
                }
                if !self.eat(')') {
                    return Err(err("missing ')'"));
                }
                Ok(Expr::Call(f, Box::new(arg), nums))
            }
            Some(Tok::Op('(')) => {
                let inner = self.expr()?;
                if !self.eat(')') {
                    return Err(err("missing ')'"));
                }
                Ok(inner)
            }
            _ => Err(err("expected a number, a series, a function or '('")),
        }
    }
}

/// Parses a formula.
///
/// # Errors
/// [`FormError`] for an empty, too long or malformed formula, or one reading more than
/// [`MAX_FORMULA_SERIES`] series.
pub fn parse(text: &str) -> Result<Expr, FormError> {
    let text = text.trim();
    if text.is_empty() {
        return Err(err("empty formula"));
    }
    if text.len() > MAX_FORMULA_LEN {
        return Err(err("formula too long"));
    }
    let mut p = Parser {
        toks: tokenize(text)?,
        pos: 0,
        depth: 0,
    };
    let e = p.expr()?;
    if p.pos != p.toks.len() {
        return Err(err("unexpected text after the formula"));
    }
    if e.series().len() > MAX_FORMULA_SERIES {
        return Err(err("too many series in one formula"));
    }
    Ok(e)
}

/// A value: a scalar or a series.
#[derive(Debug, Clone, PartialEq)]
pub enum Val {
    Num(f64),
    Ser(Series),
}

/// The series reduced to `freq` (last observation of each period, dated its first day).
#[must_use]
pub fn reduce(s: &Series, freq: Freq) -> Series {
    if s.freq >= freq {
        return s.clone();
    }
    let mut m: BTreeMap<jiff::civil::Date, f64> = BTreeMap::new();
    for (d, v) in &s.obs {
        m.insert(period_start(*d, freq), *v);
    }
    Series {
        freq,
        obs: m.into_iter().collect(),
    }
}

fn apply(op: char, a: f64, b: f64) -> Option<f64> {
    let v = match op {
        '+' => a + b,
        '-' => a - b,
        '*' => a * b,
        '/' if b != 0.0 => a / b,
        '^' => a.powf(b),
        _ => return None,
    };
    v.is_finite().then_some(v)
}

fn map(s: &Series, f: impl Fn(f64) -> Option<f64>) -> Series {
    Series {
        freq: s.freq,
        obs: s
            .obs
            .iter()
            .filter_map(|(d, v)| f(*v).filter(|x| x.is_finite()).map(|x| (*d, x)))
            .collect(),
    }
}

fn binary(op: char, a: Val, b: Val) -> Val {
    match (a, b) {
        (Val::Num(x), Val::Num(y)) => Val::Num(apply(op, x, y).unwrap_or(f64::NAN)),
        (Val::Ser(s), Val::Num(y)) => Val::Ser(map(&s, |x| apply(op, x, y))),
        (Val::Num(x), Val::Ser(s)) => Val::Ser(map(&s, |y| apply(op, x, y))),
        (Val::Ser(s), Val::Ser(t)) => {
            let freq = s.freq.max(t.freq);
            let (s, t) = (reduce(&s, freq), reduce(&t, freq));
            let obs = s
                .obs
                .iter()
                .filter_map(|(d, x)| apply(op, *x, t.at(*d)?).map(|v| (*d, v)))
                .collect();
            Val::Ser(Series { freq, obs })
        }
    }
}

fn opt(nums: &[f64], i: usize, default: usize) -> Result<usize, FormError> {
    match nums.get(i) {
        None => Ok(default),
        Some(v) if *v >= 1.0 && *v <= 520.0 && v.fract() == 0.0 => Ok(*v as usize),
        Some(_) => Err(err("window must be a whole number from 1 to 520")),
    }
}

fn call(f: Func, s: &Series, nums: &[f64]) -> Result<Series, FormError> {
    let o = &s.obs;
    let lagged = |n: usize, g: &dyn Fn(f64, f64) -> Option<f64>| Series {
        freq: s.freq,
        obs: o
            .iter()
            .enumerate()
            .skip(n)
            .filter_map(|(i, (d, v))| {
                let (_, b) = o.get(i - n)?;
                g(*v, *b).filter(|x| x.is_finite()).map(|x| (*d, x))
            })
            .collect(),
    };
    let rolling = |n: usize, g: &WindowFn<'_>| Series {
        freq: s.freq,
        obs: o
            .windows(n)
            .filter_map(|w| {
                let (d, _) = w.last()?;
                let v = g(w);
                v.is_finite().then_some((*d, v))
            })
            .collect(),
    };
    Ok(match f {
        Func::Yoy => Series {
            freq: s.freq,
            obs: yoy(s),
        },
        Func::Mom => lagged(1, &|v, b| (b != 0.0).then(|| 100.0 * (v / b - 1.0))),
        Func::Diff => lagged(opt(nums, 0, 1)?, &|v, b| Some(v - b)),
        Func::Lag => {
            let n = opt(nums, 0, 1)?;
            Series {
                freq: s.freq,
                obs: o
                    .iter()
                    .enumerate()
                    .skip(n)
                    .filter_map(|(i, (d, _))| o.get(i - n).map(|(_, b)| (*d, *b)))
                    .collect(),
            }
        }
        Func::Ma => {
            let n = opt(nums, 0, 0)?;
            if n == 0 {
                return Err(err("MA needs a window: MA(x, n)"));
            }
            rolling(n, &|w| {
                w.iter().map(|(_, v)| v).sum::<f64>() / w.len() as f64
            })
        }
        Func::Acc => {
            let n = opt(nums, 0, 0)?;
            if n == 0 {
                return Err(err("ACC needs a window: ACC(x, n)"));
            }
            rolling(n, &|w| {
                100.0 * (w.iter().map(|(_, v)| 1.0 + v / 100.0).product::<f64>() - 1.0)
            })
        }
        Func::Ann => {
            let n = opt(nums, 0, s.freq.per_year() as usize)?;
            map(s, |v| {
                Some(100.0 * ((1.0 + v / 100.0).powf(n as f64) - 1.0))
            })
        }
        Func::Log => map(s, |v| (v > 0.0).then(|| v.ln())),
        Func::Rebase => {
            let base = o.first().map(|(_, v)| *v).filter(|v| *v != 0.0);
            match base {
                Some(b) => map(s, |v| Some(100.0 * v / b)),
                None => s.clone(),
            }
        }
    })
}

/// Evaluates `e` with the series `data` (missing ones are an error).
///
/// # Errors
/// [`FormError`] for a missing series, a function applied to a scalar or a bad option.
pub fn eval(e: &Expr, data: &BTreeMap<SeriesRef, Series>) -> Result<Val, FormError> {
    Ok(match e {
        Expr::Num(v) => Val::Num(*v),
        Expr::Series(r) => Val::Ser(
            data.get(r)
                .cloned()
                .ok_or_else(|| err(format!("no data for {}", r.text())))?,
        ),
        Expr::Neg(a) => binary('*', Val::Num(-1.0), eval(a, data)?),
        Expr::Bin(op, a, b) => binary(*op, eval(a, data)?, eval(b, data)?),
        Expr::Call(f, a, nums) => match eval(a, data)? {
            Val::Ser(s) => Val::Ser(call(*f, &s, nums)?),
            Val::Num(_) => return Err(err("functions apply to series")),
        },
    })
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::float_cmp)]
    use super::*;
    use jiff::civil::Date;

    fn monthly(vals: &[f64]) -> Series {
        Series {
            freq: Freq::Monthly,
            obs: vals
                .iter()
                .enumerate()
                .map(|(i, v)| {
                    (
                        super::super::add_months(Date::constant(2024, 1, 1), i as i32),
                        *v,
                    )
                })
                .collect(),
        }
    }

    #[test]
    fn parses_and_lists_series() {
        let e = parse("yoy(FRED:cpiaucsl) - SGS:432 * 2 + (1 - -1)").unwrap();
        assert_eq!(
            e.series(),
            vec![SeriesRef::Fred("CPIAUCSL".into()), SeriesRef::Sgs(432)]
        );
        assert!(parse("FOO(SGS:1)").is_err());
        assert!(parse("SGS:1 +").is_err());
        assert!(parse("X:1").is_err());
        assert!(parse("(SGS:1").is_err());
    }

    #[test]
    fn evaluates_with_alignment_and_functions() {
        let mut data = BTreeMap::new();
        data.insert(SeriesRef::Sgs(433), monthly(&[1.0; 24]));
        // A daily series reduced to month-end values.
        let daily = Series {
            freq: Freq::Daily,
            obs: vec![
                (Date::constant(2024, 1, 15), 10.0),
                (Date::constant(2024, 1, 31), 11.0),
                (Date::constant(2024, 2, 29), 12.0),
            ],
        };
        data.insert(SeriesRef::Sgs(432), daily);
        let Val::Ser(acc) = eval(&parse("ACC(SGS:433, 12)").unwrap(), &data).unwrap() else {
            panic!()
        };
        assert_eq!(acc.obs.len(), 13);
        assert!((acc.obs[0].1 - 12.682_503_013_196_97).abs() < 1e-9);
        let Val::Ser(gap) = eval(&parse("SGS:432 - SGS:433").unwrap(), &data).unwrap() else {
            panic!()
        };
        assert_eq!(
            gap.obs,
            vec![
                (Date::constant(2024, 1, 1), 10.0),
                (Date::constant(2024, 2, 1), 11.0)
            ]
        );
        let Val::Ser(r) = eval(&parse("REBASE(SGS:432)").unwrap(), &data).unwrap() else {
            panic!()
        };
        assert_eq!(r.obs[0].1, 100.0);
        assert!(eval(&parse("MA(SGS:433)").unwrap(), &data).is_err());
        assert!(eval(&parse("FRED:X").unwrap(), &data).is_err());
    }
}
