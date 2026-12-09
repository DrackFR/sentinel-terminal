//! Injection-safe SQL text builder (SPEC-0015 §4.8 pushdown & safety rules).
//!
//! [`Sql`] can only be extended with:
//! * `&'static str` fragments — compiler constants and catalog-owned identifiers (the catalog
//!   lives in a process-lifetime `OnceLock`, so its strings are `'static`; user strings are
//!   owned `String`s parsed at run time and can never be `'static`);
//! * compiler-generated integers (CTE numbering, fixed arities);
//! * bound parameters (`$n::TYPE`), which carry every user value;
//! * host-provided canonical Parquet globs, single-quoted with `'` doubled.
//!
//! There is no constructor that accepts a run-time `String` as SQL text, so no user string
//! can reach the SQL text by construction; `tests/query_injection.rs` proves it empirically.

use std::collections::HashMap;
use std::fmt::Write as _;
use std::path::Path;

use jiff::civil::Date;
use serde::{Deserialize, Serialize};

use crate::catalog::DatasetId;

/// A bound parameter value.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", content = "value", rename_all = "snake_case")]
pub enum SqlValue {
    /// `BIGINT`.
    Int64(i64),
    /// `DOUBLE`.
    Float64(f64),
    /// `VARCHAR`.
    Utf8(String),
    /// `BOOLEAN`.
    Bool(bool),
    /// `DATE` given as ISO `YYYY-MM-DD`.
    Date(String),
}

impl SqlValue {
    fn cast(&self) -> &'static str {
        match self {
            SqlValue::Int64(_) => "BIGINT",
            SqlValue::Float64(_) => "DOUBLE",
            SqlValue::Utf8(_) => "VARCHAR",
            SqlValue::Bool(_) => "BOOLEAN",
            SqlValue::Date(_) => "DATE",
        }
    }

    fn key(&self) -> String {
        match self {
            SqlValue::Int64(v) => format!("i{v}"),
            SqlValue::Float64(v) => format!("f{:x}", v.to_bits()),
            SqlValue::Utf8(v) => format!("s{v}"),
            SqlValue::Bool(v) => format!("b{v}"),
            SqlValue::Date(v) => format!("d{v}"),
        }
    }
}

/// A positional parameter `$index` (1-based) with its role and value.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SqlParam {
    /// 1-based `$n` index.
    pub index: usize,
    /// What the parameter means (for `explain` and the executor's logs).
    pub role: String,
    /// Value.
    pub value: SqlValue,
}

/// Parameter table with de-duplication of identical values (same role-independent value
/// reuses the same `$n`).
#[derive(Debug, Default)]
pub struct Params {
    list: Vec<SqlParam>,
    index: HashMap<String, usize>,
}

/// Handle to a bound parameter.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ParamRef(usize, &'static str);

impl Params {
    /// Binds a value (re-using an identical earlier binding).
    pub fn bind(&mut self, role: &'static str, value: SqlValue) -> ParamRef {
        let key = value.key();
        let cast = value.cast();
        if let Some(i) = self.index.get(&key) {
            return ParamRef(*i, cast);
        }
        let i = self.list.len() + 1;
        self.list.push(SqlParam {
            index: i,
            role: role.to_owned(),
            value,
        });
        self.index.insert(key, i);
        ParamRef(i, cast)
    }

    /// Convenience: BIGINT.
    pub fn int(&mut self, role: &'static str, v: i64) -> ParamRef {
        self.bind(role, SqlValue::Int64(v))
    }

    /// Convenience: DOUBLE.
    pub fn float(&mut self, role: &'static str, v: f64) -> ParamRef {
        self.bind(role, SqlValue::Float64(v))
    }

    /// Convenience: VARCHAR.
    pub fn text(&mut self, role: &'static str, v: &str) -> ParamRef {
        self.bind(role, SqlValue::Utf8(v.to_owned()))
    }

    /// Convenience: DATE.
    pub fn date(&mut self, role: &'static str, d: Date) -> ParamRef {
        self.bind(role, SqlValue::Date(d.to_string()))
    }

    /// Convenience: BOOLEAN.
    pub fn boolean(&mut self, role: &'static str, v: bool) -> ParamRef {
        self.bind(role, SqlValue::Bool(v))
    }

    /// Number of distinct bound parameters so far.
    #[must_use]
    pub fn len(&self) -> usize {
        self.list.len()
    }

    /// No parameter bound yet.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.list.is_empty()
    }

    /// Final list in `$n` order.
    #[must_use]
    pub fn into_vec(self) -> Vec<SqlParam> {
        self.list
    }
}

#[derive(Debug, Clone, PartialEq)]
enum Part {
    Static(&'static str),
    Int(i64),
    /// A compiler-generated count (CTE index, column index, window size).
    Count(usize),
    Param(ParamRef),
    /// Host-provided glob literal (already validated, rendered quoted).
    Path(String),
}

/// SQL text under construction (see the module docs for the safety argument).
///
/// It tracks an upper bound of its rendered length as it grows, so the planner can enforce
/// its SQL byte budget in O(1) without rendering ([`Sql::len_bound`]).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Sql {
    parts: Vec<Part>,
    len: usize,
}

/// Length sum clamped at `usize::MAX` (a size bound, never a cut-off).
fn add_len(a: usize, b: usize) -> usize {
    usize::try_from(a as u128 + b as u128).unwrap_or(usize::MAX)
}

/// Rendered length bound of a part (integers ≤ 20 bytes, `$n::VARCHAR` ≤ 30 bytes).
fn part_len(p: &Part) -> usize {
    match p {
        Part::Static(s) => s.len(),
        Part::Int(_) | Part::Count(_) => 20,
        Part::Param(_) => 30,
        Part::Path(p) => 2 + 2 * p.len(),
    }
}

impl Sql {
    /// Empty fragment.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Fragment from a static string.
    #[must_use]
    pub fn of(s: &'static str) -> Self {
        let mut x = Self::new();
        x.s(s);
        x
    }

    fn push(&mut self, p: Part) {
        self.len = add_len(self.len, part_len(&p));
        self.parts.push(p);
    }

    /// Upper bound of the rendered length in bytes (maintained incrementally).
    #[must_use]
    pub fn len_bound(&self) -> usize {
        self.len
    }

    /// Appends static text.
    pub fn s(&mut self, t: &'static str) -> &mut Self {
        self.push(Part::Static(t));
        self
    }

    /// Appends a compiler-generated integer.
    pub fn n(&mut self, v: i64) -> &mut Self {
        self.push(Part::Int(v));
        self
    }

    /// Appends a compiler-generated count.
    pub fn u(&mut self, v: usize) -> &mut Self {
        self.push(Part::Count(v));
        self
    }

    /// Appends a bound parameter.
    pub fn p(&mut self, r: ParamRef) -> &mut Self {
        self.push(Part::Param(r));
        self
    }

    /// Appends another fragment.
    pub fn a(&mut self, other: &Sql) -> &mut Self {
        self.parts.extend(other.parts.iter().cloned());
        self.len = add_len(self.len, other.len);
        self
    }

    /// Appends a generated name `<prefix><n>` (e.g. `n12`).
    pub fn name(&mut self, prefix: &'static str, i: usize) -> &mut Self {
        self.s(prefix).u(i)
    }

    /// Appends the quoted Parquet glob of a dataset under the host-provided root.
    pub fn parquet_glob(&mut self, root: &Path, d: DatasetId) -> &mut Self {
        let mut p = root.to_string_lossy().replace('\\', "/");
        while p.ends_with('/') {
            p.pop();
        }
        p.push('/');
        p.push_str(d.name());
        p.push_str("/**/*.parquet");
        self.push(Part::Path(p));
        self
    }

    /// Joins fragments with a static separator.
    #[must_use]
    pub fn join(items: &[Sql], sep: &'static str) -> Sql {
        let mut out = Sql::new();
        for (i, it) in items.iter().enumerate() {
            if i > 0 {
                out.s(sep);
            }
            out.a(it);
        }
        out
    }

    /// Whether empty.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.parts.is_empty()
    }

    /// Renders the final text.
    #[must_use]
    pub fn render(&self) -> String {
        let mut out = String::new();
        for p in &self.parts {
            match p {
                Part::Static(s) => out.push_str(s),
                Part::Int(v) => {
                    let _ = write!(out, "{v}");
                }
                Part::Count(v) => {
                    let _ = write!(out, "{v}");
                }
                Part::Param(ParamRef(i, cast)) => {
                    let _ = write!(out, "${i}::{cast}");
                }
                Part::Path(p) => {
                    out.push('\'');
                    out.push_str(&p.replace('\'', "''"));
                    out.push('\'');
                }
            }
        }
        out
    }
}

/// Builds a fragment from parts: `sql!(x; "a", expr_sql, "b")`.
#[macro_export]
#[doc(hidden)]
macro_rules! sqlf {
    ($($part:expr),* $(,)?) => {{
        let mut __s = $crate::query::sqlgen::Sql::new();
        $( $crate::query::sqlgen::Push::push_to($part, &mut __s); )*
        __s
    }};
}

/// Things that can be appended to [`Sql`] by [`sqlf!`].
pub trait Push {
    /// Appends `self`.
    fn push_to(self, s: &mut Sql);
}

impl Push for &'static str {
    fn push_to(self, s: &mut Sql) {
        s.s(self);
    }
}

impl Push for &Sql {
    fn push_to(self, s: &mut Sql) {
        s.a(self);
    }
}

impl Push for Sql {
    fn push_to(self, s: &mut Sql) {
        s.a(&self);
    }
}

impl Push for ParamRef {
    fn push_to(self, s: &mut Sql) {
        s.p(self);
    }
}

impl Push for i64 {
    fn push_to(self, s: &mut Sql) {
        s.n(self);
    }
}

impl Push for usize {
    fn push_to(self, s: &mut Sql) {
        s.u(self);
    }
}
