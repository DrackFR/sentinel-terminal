//! SQQ type checker: canonical AST → typed IR (SPEC-0015 §4.6, §4.7).
//!
//! Resolves names (fields through the catalog; functions, constructors, stages, options and
//! accessors only through the function registry), inlines `let` bindings, resolves relative
//! dates against `as_of`, gates datasets, and enforces every typing and PIT error code.

use std::collections::{BTreeMap, BTreeSet};

use jiff::civil::Date;
use jiff::Timestamp;
use sentinel_core::{CurrencyCode, ExchangeMic, Figi, Lei, OpenDataId, SeriesId};

use super::ast::{
    expr_to_sqq, Adjust, Arg, BinOp, DBound, Expr, ExprKind, Fill, Freq, Item, MetaKind, PValue,
    Pit, QueryAst, RBound, Shape, UExpr, UKind, OPTION_VALUES,
};
use super::dates::{self, approx_days, check_duration, resolve_bound, Anchor, BoundKind};
use super::error::{ErrorCode, QResult, QueryError, Span};
use super::ir::{
    fiscal_ordinal, CalSpec, Carrier, CumOp, DeltaKind, EstPeriod, FaPeriod, FieldNode, LeafSpec,
    Lit, MultiSpec, Node, PeriodSel, ROptions, ScalarFn, Scale, TExpr, TItem, TQuery, TUniverse,
    TsOp, Ty, Window, XsOp,
};
use super::lexer::DUnit;
use super::parser::{self, AMBIGUOUS_AGGREGATES};
use crate::catalog::{
    self, DatasetId, DatasetProbe, FieldDef, FieldKind, FunctionDef, ParamType, PeriodModel,
    ValueType, COMMON_PARAMS,
};

/// Limits (§4.6.12).
pub const MAX_SELECT_ITEMS: usize = 64;
/// Max `let` bindings.
pub const MAX_LETS: usize = 32;
/// Max group keys.
pub const MAX_GROUP_KEYS: usize = 8;
/// Max named params per field call.
pub const MAX_FIELD_PARAMS: usize = 12;
/// Max distinct `of` instruments.
pub const MAX_LOOKUPS: usize = 16;
/// Max `let`-expanded nodes.
pub const MAX_NODES: usize = 20_000;
/// Running budget of typed nodes built per query (3 × [`MAX_NODES`]; `E400`).
pub const MAX_TYPED_NODES: usize = 60_000;
/// Max expression depth.
pub const MAX_DEPTH: u32 = 64;
/// Max estimated output cells.
pub const MAX_CELLS: u64 = 50_000_000;
/// Max periods per range.
pub const MAX_PERIODS: i64 = 40;
/// Max buckets for `xs.bucket`.
pub const MAX_BUCKETS: i64 = 1_000;
/// Upper bound of step counts (`ts.lag`/`diff`/`pct_change`/`ret` `n`, `ts.ewm` halflife,
/// `fill prev(n)`), equal to the `7830B` window limit (§4.6.12, `E109`).
pub const MAX_STEPS: i64 = 7_830;
/// Upper bound of `xs.top`/`xs.bottom` `n` (§4.6.12, `E109`).
pub const MAX_TOP: i64 = 20_000;
/// Upper bound of `|offset|` (§4.6.12, `E109`).
pub const MAX_OFFSET: i64 = 400;

/// Calendar days spanned by `n` units, `E121` on overflow.
fn span_days(n: i64, unit: DUnit, span: Span) -> QResult<i64> {
    approx_days(n, unit)
        .ok_or_else(|| err(ErrorCode::InvalidDuration, span, "duration out of range"))
}

/// Checked addition of look-back days (`E127` on overflow; never clamped).
fn add_days_checked(a: i64, b: i64, span: Span) -> QResult<i64> {
    a.checked_add(b)
        .ok_or_else(|| dates::out_of_range(span, "look-back window"))
}

/// `fill prev(n)` bound (`E109`).
fn check_prev(n: u32, span: Span) -> QResult<()> {
    if n == 0 || i64::from(n) > MAX_STEPS {
        return Err(err(
            ErrorCode::InvalidInteger,
            span,
            "`prev(n)` needs 1 <= n <= 7830",
        ));
    }
    Ok(())
}

/// Python-side keyword arguments merged into the AST (`sq.query(q, as_of=..., ...)`).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct QueryKwargs {
    /// `as_of=` (RFC 3339).
    pub as_of: Option<String>,
    /// `adjustment=`.
    pub adjustment: Option<Adjust>,
    /// `pit=`.
    pub pit: Option<Pit>,
    /// `shape=`.
    pub shape: Option<Shape>,
    /// Job `as_of_ceiling` (ns), enforced at compile time when known.
    pub as_of_ceiling_ns: Option<i64>,
}

/// Merges kwargs into the AST (`E301`/`E302`): the stage and the kwarg must agree when both
/// are given; a kwarg alone fills the stage.
pub fn apply_kwargs(ast: &QueryAst, kw: &QueryKwargs) -> QResult<QueryAst> {
    let mut out = ast.clone();
    let stage_span = ast.as_of.as_ref().map_or(Span::default(), |a| a.span);
    match (&mut out.as_of, &kw.as_of) {
        (None, None) => {
            return Err(QueryError::new(
                ErrorCode::MissingAsOf,
                Span::default(),
                "`as_of` is mandatory",
            )
            .with_hint("add `| as_of <UTC instant>` or pass `as_of=` (Rule D3)"))
        }
        (Some(st), Some(k)) => {
            let kts: Timestamp = k.parse().map_err(|_| {
                QueryError::new(
                    ErrorCode::InvalidTimestamp,
                    stage_span,
                    "`as_of=` is not an RFC 3339 instant",
                )
            })?;
            if parser::ts_to_string(kts) != st.ts {
                return Err(QueryError::new(
                    ErrorCode::ConflictingAsOf,
                    stage_span,
                    "the `as_of` stage and the `as_of=` argument disagree",
                ));
            }
        }
        (None, Some(k)) => {
            let kts: Timestamp = k.parse().map_err(|_| {
                QueryError::new(
                    ErrorCode::InvalidTimestamp,
                    Span::default(),
                    "`as_of=` is not an RFC 3339 instant",
                )
            })?;
            out.as_of = Some(super::ast::AsOfStage {
                ts: parser::ts_to_string(kts),
                pit: Pit::Rolling,
                adjust: None,
                currency: None,
                span: Span::default(),
            });
        }
        (Some(_), None) => {}
    }
    if let Some(st) = &mut out.as_of {
        if let Some(adj) = kw.adjustment {
            match st.adjust {
                Some(a) if a != adj => {
                    return Err(QueryError::new(
                        ErrorCode::ConflictingAsOf,
                        stage_span,
                        "the `adjust` option and the `adjustment=` argument disagree",
                    ))
                }
                _ => st.adjust = Some(adj),
            }
        }
        if let Some(p) = kw.pit {
            if p != Pit::Rolling {
                if ast
                    .as_of
                    .as_ref()
                    .is_some_and(|a| a.pit != p && a.pit != Pit::Rolling)
                {
                    return Err(QueryError::new(
                        ErrorCode::ConflictingAsOf,
                        stage_span,
                        "the `pit` option and the `pit=` argument disagree",
                    ));
                }
                st.pit = p;
            }
        }
    }
    if let Some(s) = kw.shape {
        if s == Shape::Wide {
            out.shape = Shape::Wide;
        }
    }
    Ok(out)
}

/// Type-checks a (kwargs-merged) AST.
pub fn check(ast: &QueryAst, probe: &DatasetProbe, kw: &QueryKwargs) -> QResult<TQuery> {
    if let Some(err) = catalog::catalog_error() {
        return Err(QueryError::new(
            ErrorCode::CatalogUnavailable,
            Span::default(),
            format!("field catalog failed to load: {err}"),
        ));
    }
    let ast = apply_kwargs(ast, kw)?;
    // The single validation pass (caps, lexical rules, `let`-expansion bound with one
    // running total) runs before anything else touches the AST, whatever its origin.
    super::validate::validate_ast(&ast)?;
    let Some(as_of) = &ast.as_of else {
        return Err(QueryError::new(
            ErrorCode::MissingAsOf,
            Span::default(),
            "`as_of` is mandatory",
        ));
    };
    let ts: Timestamp = as_of.ts.parse().map_err(|_| {
        QueryError::new(
            ErrorCode::InvalidTimestamp,
            as_of.span,
            "malformed `as_of` instant",
        )
    })?;
    let anchor = Anchor::new(ts, as_of.span)?;
    if let Some(ceiling) = kw.as_of_ceiling_ns {
        if anchor.as_of_ns() > ceiling {
            return Err(QueryError::new(
                ErrorCode::AsOfAboveCeiling,
                as_of.span,
                "`as_of` is later than this job's ceiling",
            ));
        }
    }
    let mut c = Checker::new(probe, anchor, as_of.pit, as_of.adjust);
    if let Some(cur) = &as_of.currency {
        if CurrencyCode::parse(cur).is_err() {
            return Err(QueryError::new(
                ErrorCode::InvalidIdentifier,
                as_of.span,
                "invalid ISO currency code in `as_of ... currency`",
            ));
        }
        c.stage_currency = Some(cur.clone());
    }
    c.run(&ast)
}

#[derive(Debug, Clone, Default)]
struct ItemState {
    dates: Option<((Date, Date), Span)>,
    freq: Option<(Freq, Span)>,
    has_fill: bool,
    prefix: usize,
}

#[derive(Debug, Clone, Default)]
struct Cx {
    depth: u32,
    in_fn_arg: bool,
    in_window: bool,
    in_of: bool,
    in_screen: bool,
    grouped: bool,
    order: bool,
    currency: Option<String>,
    lookback: i64,
    lag_steps: usize,
}

struct Checker<'a> {
    probe: &'a DatasetProbe,
    anchor: Anchor,
    pit: Pit,
    adjust: Option<Adjust>,
    main_freq: Freq,
    main_range: (Date, Date),
    lets: BTreeMap<String, Expr>,
    let_stack: Vec<String>,
    let_uses: BTreeMap<String, usize>,
    datasets: BTreeSet<DatasetId>,
    needs_adjust: Option<Span>,
    carrier: Option<Carrier>,
    item: ItemState,
    multi: Option<(PeriodSel, String, Span)>,
    item_multi: bool,
    lookups: BTreeSet<String>,
    lookback_days: i64,
    /// Span of the construct that set the largest look-back (`E127` on the scan start).
    lookback_span: Span,
    /// Typed nodes built so far (running budget, `E400`).
    typed_nodes: usize,
    notes: Vec<String>,
    select_aliases: Vec<String>,
    key_aliases: Vec<String>,
    saved_stack: Vec<String>,
    shape: Shape,
    stage_currency: Option<String>,
}

fn err(code: ErrorCode, span: Span, msg: impl Into<String>) -> QueryError {
    QueryError::new(code, span, msg)
}

fn levenshtein(a: &str, b: &str) -> usize {
    let b: Vec<char> = b.chars().collect();
    let mut prev: Vec<usize> = (0..=b.len()).collect();
    for (i, ca) in a.chars().enumerate() {
        let mut cur = vec![i + 1; b.len() + 1];
        for (j, cb) in b.iter().enumerate() {
            let cost = usize::from(ca != *cb);
            cur[j + 1] = (prev[j] + cost).min(prev[j + 1] + 1).min(cur[j] + 1);
        }
        prev = cur;
    }
    prev[b.len()]
}

/// Up to three nearest catalog/registry names.
fn nearest(name: &str) -> Vec<&'static str> {
    let mut cands: Vec<(usize, &'static str)> = catalog::fields()
        .iter()
        .map(|f| f.id.as_str())
        .chain(catalog::functions().iter().map(|f| f.name))
        .map(|n| (levenshtein(name, n), n))
        .collect();
    cands.sort();
    cands.into_iter().take(3).map(|(_, n)| n).collect()
}

fn unknown(name: &str, span: Span) -> QueryError {
    let near = nearest(name);
    err(
        ErrorCode::UnknownFunction,
        span,
        "name not found in the field catalog or the function registry",
    )
    .with_hint(format!("did you mean: {}", near.join(", ")))
}

fn word_of(pv: &PValue) -> Option<&str> {
    match pv {
        PValue::Expr { e } => match &e.kind {
            ExprKind::Name { v } if !v.contains('.') => Some(v.as_str()),
            ExprKind::Enum { v } => Some(v.as_str()),
            _ => None,
        },
        _ => None,
    }
}

fn str_of(pv: &PValue) -> Option<&str> {
    match pv {
        PValue::Expr { e } => match &e.kind {
            ExprKind::Str { v } => Some(v.as_str()),
            _ => None,
        },
        _ => None,
    }
}

fn is_param_enum_word(w: &str) -> bool {
    COMMON_PARAMS
        .iter()
        .chain(catalog::fields().iter().flat_map(|f| f.params.iter()))
        .any(|p| matches!(p.ty, ParamType::Enum(vals) if vals.contains(&w)))
        || catalog::ROLLING_REDUCERS.contains(&w)
        || matches!(w, "median" | "consensus" | "guidance" | "mean" | "std")
}

fn value_type_ty(v: ValueType) -> Ty {
    match v {
        ValueType::F64 => Ty::F64,
        ValueType::I64 => Ty::I64,
        ValueType::Bool => Ty::Bool,
        ValueType::Utf8 => Ty::Utf8,
        ValueType::Date => Ty::Date,
    }
}

fn meta_ty(m: MetaKind) -> Ty {
    match m {
        MetaKind::Date | MetaKind::PeriodEnd => Ty::Date,
        MetaKind::KnownAt => Ty::Ts,
        MetaKind::VintageId | MetaKind::Currency => Ty::Utf8,
    }
}

/// Builtin functions the type checker implements (resolved only via the registry).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Builtin {
    TsWin(&'static str),
    TsCum(&'static str),
    TsLag,
    TsDiff,
    TsPctChange,
    TsRet,
    TsCumret,
    TsEwm,
    Rolling,
    Xs(&'static str),
    Of,
    Scalar(ScalarFn),
    EvalDate,
}

const TS_WIN: &[&str] = &[
    "ts.avg",
    "ts.sum",
    "ts.min",
    "ts.max",
    "ts.median",
    "ts.std",
    "ts.var",
    "ts.skew",
    "ts.kurt",
    "ts.quantile",
    "ts.first",
    "ts.last",
    "ts.count",
    "ts.product",
    "ts.cagr",
    "ts.corr",
    "ts.cov",
    "ts.beta",
    "ts.alpha",
    "ts.rsq",
];
const TS_CUM: &[&str] = &["ts.cumsum", "ts.cumprod", "ts.cummax", "ts.cummin"];
const XS: &[&str] = &[
    "xs.rank",
    "xs.pct_rank",
    "xs.zscore",
    "xs.demean",
    "xs.winsorize",
    "xs.bucket",
    "xs.neutralize",
    "xs.top",
    "xs.bottom",
    "xs.avg",
    "xs.sum",
    "xs.median",
    "xs.min",
    "xs.max",
    "xs.std",
    "xs.var",
    "xs.skew",
    "xs.kurt",
    "xs.count",
    "xs.quantile",
    "xs.wavg",
    "xs.corr",
    "xs.cov",
];
const SCALARS: &[(&str, ScalarFn)] = &[
    ("abs", ScalarFn::Abs),
    ("sign", ScalarFn::Sign),
    ("sqrt", ScalarFn::Sqrt),
    ("exp", ScalarFn::Exp),
    ("log", ScalarFn::Ln),
    ("log10", ScalarFn::Log10),
    ("ceil", ScalarFn::Ceil),
    ("floor", ScalarFn::Floor),
    ("round", ScalarFn::Round),
    ("mod", ScalarFn::Mod),
    ("pow", ScalarFn::Pow),
    ("clip", ScalarFn::Clip),
    ("least", ScalarFn::Least),
    ("greatest", ScalarFn::Greatest),
    ("coalesce", ScalarFn::Coalesce),
    ("if_else", ScalarFn::IfElse),
    ("is_null", ScalarFn::IsNull),
    ("lower", ScalarFn::Lower),
    ("upper", ScalarFn::Upper),
    ("len", ScalarFn::Len),
    ("contains", ScalarFn::Contains),
    ("starts_with", ScalarFn::StartsWith),
    ("ends_with", ScalarFn::EndsWith),
    ("concat", ScalarFn::Concat),
    ("year", ScalarFn::Year),
    ("quarter", ScalarFn::Quarter),
    ("month", ScalarFn::Month),
    ("day", ScalarFn::Day),
    ("weekday", ScalarFn::Weekday),
    ("days_between", ScalarFn::DaysBetween),
];

/// Universe constructors the checker implements.
pub const UNIVERSE_CONSTRUCTORS: &[&str] = &[
    "ids",
    "members",
    "watchlist",
    "saved",
    "screen",
    "holdings",
    "portfolio",
    "peers",
    "all",
    "listing",
    "primary",
];
/// Stage keywords the checker implements.
pub const STAGES: &[&str] = &[
    "universe", "let", "where", "select", "group by", "dates", "as_of", "order", "limit", "shape",
    "options",
];

/// Builtin for a canonical (non-alias) registry name.
#[must_use]
pub fn builtin(name: &str) -> Option<Builtin> {
    if let Some(n) = TS_WIN.iter().find(|n| **n == name) {
        return Some(Builtin::TsWin(n));
    }
    if let Some(n) = TS_CUM.iter().find(|n| **n == name) {
        return Some(Builtin::TsCum(n));
    }
    if let Some(n) = XS.iter().find(|n| **n == name) {
        return Some(Builtin::Xs(n));
    }
    if let Some((_, f)) = SCALARS.iter().find(|(n, _)| *n == name) {
        return Some(Builtin::Scalar(*f));
    }
    Some(match name {
        "ts.lag" => Builtin::TsLag,
        "ts.diff" => Builtin::TsDiff,
        "ts.pct_change" => Builtin::TsPctChange,
        "ts.ret" => Builtin::TsRet,
        "ts.cumret" => Builtin::TsCumret,
        "ts.ewm" => Builtin::TsEwm,
        "rolling" => Builtin::Rolling,
        "of" => Builtin::Of,
        "eval_date" => Builtin::EvalDate,
        _ => return None,
    })
}

/// Every name the type checker accepts besides fields (for the registry set-equality test):
/// implemented builtins, registry aliases of implemented builtins, universe constructors,
/// stages, `options.<key>` and `.<meta>` accessors.
#[must_use]
pub fn accepted_names() -> BTreeSet<String> {
    let mut out: BTreeSet<String> = BTreeSet::new();
    for n in TS_WIN.iter().chain(TS_CUM).chain(XS) {
        out.insert((*n).to_owned());
    }
    for (n, _) in SCALARS {
        out.insert((*n).to_owned());
    }
    for n in [
        "ts.lag",
        "ts.diff",
        "ts.pct_change",
        "ts.ret",
        "ts.cumret",
        "ts.ewm",
        "rolling",
        "of",
        "eval_date",
    ] {
        out.insert(n.to_owned());
    }
    for f in catalog::functions() {
        if let Some(t) = f.alias_of {
            if builtin(t).is_some() || UNIVERSE_CONSTRUCTORS.contains(&t) {
                out.insert(f.name.to_owned());
            }
        }
    }
    for n in UNIVERSE_CONSTRUCTORS.iter().chain(STAGES) {
        out.insert((*n).to_owned());
    }
    for (k, _) in OPTION_VALUES {
        out.insert(format!("options.{k}"));
    }
    for m in MetaKind::ALL {
        out.insert(format!(".{}", m.as_str()));
    }
    out
}

enum Bound<'e> {
    E(&'e Expr),
    P(&'e PValue),
}

impl Bound<'_> {
    fn span(&self) -> Span {
        match self {
            Bound::E(e) => e.span,
            Bound::P(p) => p.span(),
        }
    }

    fn expr(&self) -> Option<&Expr> {
        match self {
            Bound::E(e) => Some(e),
            Bound::P(PValue::Expr { e }) => Some(e),
            Bound::P(_) => None,
        }
    }
}

impl<'a> Checker<'a> {
    fn new(probe: &'a DatasetProbe, anchor: Anchor, pit: Pit, adjust: Option<Adjust>) -> Self {
        Self {
            probe,
            anchor,
            pit,
            adjust,
            main_freq: Freq::D,
            main_range: (anchor.date, anchor.date),
            lets: BTreeMap::new(),
            let_stack: Vec::new(),
            let_uses: BTreeMap::new(),
            datasets: BTreeSet::new(),
            needs_adjust: None,
            carrier: None,
            item: ItemState::default(),
            multi: None,
            item_multi: false,
            lookups: BTreeSet::new(),
            lookback_days: 0,
            lookback_span: Span::default(),
            typed_nodes: 0,
            notes: Vec::new(),
            select_aliases: Vec::new(),
            key_aliases: Vec::new(),
            saved_stack: Vec::new(),
            shape: Shape::Long,
            stage_currency: None,
        }
    }

    fn need(&mut self, d: DatasetId, span: Span) -> QResult<()> {
        if !self.probe.has(d) {
            return Err(QueryError::dataset_unavailable(d, span));
        }
        self.datasets.insert(d);
        Ok(())
    }

    // -----------------------------------------------------------------------------------
    // Query
    // -----------------------------------------------------------------------------------

    fn run(&mut self, ast: &QueryAst) -> QResult<TQuery> {
        self.shape = ast.shape;
        // Calendar.
        if let Some(ds) = &ast.dates {
            let (lo, _) = resolve_bound(&ds.lo, &self.anchor, ds.span)?;
            let (hi, _) = resolve_bound(&ds.hi, &self.anchor, ds.span)?;
            if lo > hi {
                return Err(err(
                    ErrorCode::InvalidRange,
                    ds.span,
                    "`dates` range has lo > hi",
                ));
            }
            self.main_range = (lo, hi);
            self.main_freq = ds.freq;
            self.notes.push(format!(
                "dates {}..{} resolved to {lo}..{hi} (freq {}, anchored to date(as_of) = {})",
                ds.lo,
                ds.hi,
                ds.freq.as_str(),
                self.anchor.date
            ));
        } else {
            let d = dates::add_weekdays(self.anchor.date, 0).unwrap_or(self.anchor.date);
            self.main_range = (d, d);
            self.notes.push(format!(
                "no `dates` stage: single evaluation date {d} (last weekday <= date(as_of))"
            ));
        }
        // Lets.
        if ast.lets.len() > MAX_LETS {
            return Err(QueryError::too_large(
                "more than 32 `let` bindings",
                ast.lets[MAX_LETS].span,
            ));
        }
        for l in &ast.lets {
            self.lets.insert(l.name.clone(), l.expr.clone());
        }
        // Universe.
        let Some(u) = &ast.universe else {
            return Err(err(
                ErrorCode::MissingUniverse,
                Span::default(),
                "the query has no `universe` stage",
            ));
        };
        let universe = self.universe(u, 0)?;
        self.carrier = universe.carrier();
        if ast.select.is_empty() {
            return Err(err(
                ErrorCode::MissingSelect,
                Span::default(),
                "the query has no `select` item",
            ));
        }
        if ast.select.len() > MAX_SELECT_ITEMS {
            return Err(QueryError::too_large(
                "more than 64 select items",
                ast.select[MAX_SELECT_ITEMS].expr.span,
            ));
        }
        // Where.
        let mut preds: Vec<TExpr> = Vec::with_capacity(ast.wheres.len());
        for w in &ast.wheres {
            let t = self.expr(w, &Cx::default())?;
            if !matches!(t.ty, Ty::Bool | Ty::Null) {
                return Err(err(
                    ErrorCode::TypeMismatch,
                    w.span,
                    "`where` needs a boolean expression",
                ));
            }
            preds.push(t);
        }
        // AND-combined as a balanced tree, so thousands of `where` stages (possible through
        // AST JSON) never make a deep typed tree: depth grows with log2 of their number.
        let where_pred = and_balanced(preds);
        // Group keys.
        let grouped = ast.group_by.is_some();
        let mut keys: Vec<TItem> = Vec::new();
        if let Some(g) = &ast.group_by {
            if g.len() > MAX_GROUP_KEYS {
                return Err(QueryError::too_large(
                    "more than 8 group keys",
                    g[MAX_GROUP_KEYS].expr.span,
                ));
            }
            if ast.shape == Shape::Wide {
                return Err(err(
                    ErrorCode::GroupShapeUnsupported,
                    g[0].expr.span,
                    "`group by` cannot be combined with `shape wide`",
                ));
            }
            for k in g {
                self.item = ItemState::default();
                let t = self.expr(&k.expr, &Cx::default())?;
                if !matches!(t.ty, Ty::Utf8 | Ty::I64 | Ty::Bool | Ty::Date) {
                    return Err(err(
                        ErrorCode::InvalidGroupKey,
                        k.expr.span,
                        "group keys must be utf8, i64, bool or date",
                    )
                    .with_hint("bucket numeric keys with `xs.bucket(x, n)` or `round(x)`"));
                }
                let name = k.alias.clone().unwrap_or_else(|| expr_to_sqq(&k.expr));
                if let Some(a) = &k.alias {
                    self.check_alias_clash(a, k.expr.span)?;
                    self.key_aliases.push(a.clone());
                } else {
                    self.key_aliases.push(String::new());
                }
                keys.push(TItem {
                    name,
                    expr: t,
                    cal: 1,
                    scale: None,
                    unit: None,
                    multi: false,
                });
            }
        }
        // Calendars: 0 = base (planner), 1 = main.
        let main = CalSpec {
            lo: self.main_range.0,
            hi: self.main_range.1,
            freq: self.main_freq,
        };
        let mut calendars = vec![main, main];
        let mut cal_prefix = vec![0usize, 0usize];
        // Span that produced each calendar (`E127` spans, review N8).
        let main_span = ast
            .dates
            .as_ref()
            .map(|d| d.span)
            .or_else(|| ast.as_of.as_ref().map(|a| a.span))
            .unwrap_or_default();
        let mut cal_spans = vec![main_span, main_span];
        let opts = self.options(ast)?;
        let query_fill = ast.dates.as_ref().map_or(Fill::None, |d| d.fill);
        // Items.
        let mut items: Vec<TItem> = Vec::new();
        for (idx, it) in ast.select.iter().enumerate() {
            self.item = ItemState::default();
            self.item_multi = false;
            let cx = Cx {
                grouped,
                currency: self.stage_currency.clone(),
                ..Cx::default()
            };
            let mut t = self.expr(&it.expr, &cx)?;
            if grouped {
                self.check_grouped_item(&t, it)?;
            }
            let name = it.alias.clone().unwrap_or_else(|| expr_to_sqq(&it.expr));
            if let Some(a) = &it.alias {
                self.check_alias_clash(a, it.expr.span)?;
            }
            // Item calendar.
            let cal = if self.item.dates.is_some() || self.item.freq.is_some() {
                let (lo, hi) = self.item.dates.map_or(self.main_range, |(r, _)| r);
                let freq = self.item.freq.map_or(self.main_freq, |(f, _)| f);
                let spec = CalSpec { lo, hi, freq };
                if spec == main {
                    1
                } else if let Some(i) = calendars.iter().skip(2).position(|c| *c == spec) {
                    i + 2
                } else {
                    calendars.push(spec);
                    cal_prefix.push(0);
                    cal_spans.push(it.expr.span);
                    calendars.len() - 1
                }
            } else {
                1
            };
            // Query-level fill.
            if let Fill::Prev(n) = query_fill {
                check_prev(n, ast.dates.as_ref().map_or(Span::default(), |d| d.span))?;
                if !grouped && !self.item.has_fill && t.ty != Ty::Null {
                    let ty = t.ty;
                    t = TExpr::new(
                        ty,
                        Node::Fill {
                            arg: Box::new(t),
                            steps: n,
                        },
                    );
                    self.item.prefix = self.item.prefix.max(n as usize);
                    let days =
                        span_days(i64::from(n), self.step_unit(self.main_freq), it.expr.span)?;
                    self.note_lookback(days, it.expr.span);
                }
            }
            if let Some(p) = cal_prefix.get_mut(cal) {
                *p = (*p).max(self.item.prefix);
            }
            let bare = bare_field(&it.expr);
            let unit = bare.map(|f| f.unit.as_str());
            let mut scale = per_field_scale(&it.expr);
            if scale.is_none() {
                if let (Some(s), Some(f)) = (opts.scale, bare) {
                    if f.is_scalable() {
                        scale = Some(s);
                        t = TExpr::new(
                            Ty::F64,
                            Node::Bin(
                                BinOp::Div,
                                Box::new(t),
                                Box::new(TExpr::new(Ty::F64, Node::Lit(Lit::F64(s.divisor())))),
                            ),
                        );
                    }
                }
            }
            let multi = self.item_multi;
            self.select_aliases
                .push(it.alias.clone().unwrap_or_default());
            items.push(TItem {
                name: name.clone(),
                expr: t,
                cal,
                scale,
                unit: unit.map(static_unit),
                multi,
            });
            // addcols = meta
            if opts.addcols_meta && !grouped {
                if let Some(f) = bare {
                    if f.kind != FieldKind::Derived && f.kind != FieldKind::Member {
                        for m in f.meta.clone() {
                            let me = Expr::new(
                                ExprKind::Meta {
                                    base: Box::new(it.expr.clone()),
                                    meta: m,
                                },
                                it.expr.span,
                            );
                            self.item = ItemState::default();
                            let tm = self.expr(
                                &me,
                                &Cx {
                                    currency: self.stage_currency.clone(),
                                    ..Cx::default()
                                },
                            )?;
                            items.push(TItem {
                                name: format!("{name}__{}", m.as_str()),
                                expr: tm,
                                cal,
                                scale: None,
                                unit: None,
                                multi,
                            });
                            self.select_aliases.push(String::new());
                        }
                    }
                }
            }
            let _ = idx;
        }
        if items.len() > MAX_SELECT_ITEMS {
            return Err(QueryError::too_large(
                "more than 64 output items (including `addcols = meta`)",
                Span::default(),
            ));
        }
        // Order.
        let order = match &ast.order {
            None => None,
            Some(o) => {
                if opts.sort_id_date {
                    return Err(err(
                        ErrorCode::SortConflictsWithOrder,
                        o.expr.span,
                        "`sort = id_date` conflicts with an `order` stage",
                    ));
                }
                self.item = ItemState::default();
                let cx = Cx {
                    order: true,
                    grouped,
                    ..Cx::default()
                };
                let t = self.expr(&o.expr, &cx)?;
                Some((t, o.desc))
            }
        };
        if let Some((_, _, sp)) = &self.multi {
            if ast.shape == Shape::Wide {
                return Err(err(
                    ErrorCode::MultiPeriodRequiresLong,
                    *sp,
                    "period ranges need `shape long`",
                ));
            }
        }
        if let Some(sp) = self.needs_adjust {
            if self.adjust.is_none() {
                return Err(err(ErrorCode::MissingAdjustment, sp, "this field is adjustment-sensitive and needs an explicit adjustment mode")
                    .with_hint("add `adjust raw`, `adjust split_adjusted` or `adjust total_return` to the `as_of` stage"));
            }
            if self.adjust != Some(Adjust::Raw) {
                self.need(DatasetId::CorporateActions, sp)?;
            }
        }
        if self.lookups.len() > MAX_LOOKUPS {
            return Err(QueryError::too_large(
                "more than 16 distinct `of(...)` instruments",
                Span::default(),
            ));
        }
        // Size estimate.
        let mut n_dates: u64 = 0;
        for (i, c) in calendars.iter().enumerate().skip(1) {
            if i == 1 || items.iter().any(|it| it.cal == i) {
                n_dates += dates::calendar(c.lo, c.hi, c.freq, Span::default())?.len() as u64;
            }
        }
        let periods = self.multi.as_ref().map_or(1, |(s, _, _)| s.count().max(1)) as u64;
        let cells = n_dates
            .checked_mul(universe.estimate())
            .and_then(|x| x.checked_mul((items.len() + keys.len() + 2) as u64))
            .and_then(|x| x.checked_mul(periods));
        if cells.is_none_or(|c| c > MAX_CELLS) {
            return Err(QueryError::too_large(
                "estimated output larger than 50,000,000 cells",
                Span::default(),
            ));
        }
        for (name, n) in &self.let_uses {
            if let Some(e) = self.lets.get(name) {
                self.notes.push(format!(
                    "let {name} = {} (inlined at {n} use site(s))",
                    expr_to_sqq(e)
                ));
            }
        }
        let multi = self.multi.as_ref().map(|(sel, _, _)| MultiSpec {
            sel: *sel,
            item: items.iter().position(|i| i.multi).unwrap_or(0),
        });
        // The parser enforces this for text; an AST that arrived as JSON is checked here.
        if let Some(l) = ast.limit {
            if !(1..=super::parser::MAX_LIMIT).contains(&l) {
                return Err(QueryError::new(
                    ErrorCode::InvalidInteger,
                    Span::default(),
                    "`limit n` needs 1 <= n <= 20000",
                ));
            }
        }
        Ok(TQuery {
            anchor: self.anchor,
            pit: self.pit,
            adjust: self.adjust,
            universe,
            where_pred,
            keys,
            items,
            order,
            limit: ast.limit,
            shape: ast.shape,
            options: opts,
            calendars,
            cal_prefix,
            multi,
            datasets: self.datasets.clone(),
            lookups: self.lookups.clone(),
            lookback_days: self.lookback_days,
            lookback_span: self.lookback_span,
            cal_spans,
            typed_nodes: self.typed_nodes,
            notes: self.notes.clone(),
        })
    }

    /// Records a look-back (days) and the span of the construct that needs it.
    fn note_lookback(&mut self, days: i64, span: Span) {
        if days > self.lookback_days {
            self.lookback_days = days;
            self.lookback_span = span;
        }
    }

    fn step_unit(&self, f: Freq) -> DUnit {
        match f {
            Freq::D => DUnit::B,
            Freq::W => DUnit::W,
            Freq::M => DUnit::M,
            Freq::Q => DUnit::Q,
            Freq::Y => DUnit::Y,
        }
    }

    fn check_alias_clash(&self, alias: &str, span: Span) -> QResult<()> {
        if self.lets.contains_key(alias) {
            return Err(err(
                ErrorCode::DuplicateParameter,
                span,
                "a name is both a `let` binding and an output alias",
            ));
        }
        if self.select_aliases.iter().any(|a| a == alias)
            || self.key_aliases.iter().any(|a| a == alias)
        {
            return Err(err(
                ErrorCode::DuplicateParameter,
                span,
                "output alias used twice",
            ));
        }
        Ok(())
    }

    fn options(&self, ast: &QueryAst) -> QResult<ROptions> {
        let o = &ast.options;
        Ok(ROptions {
            nulls: match o.nulls.as_deref() {
                None | Some("keep") => "keep",
                Some("drop_empty_rows") => "drop_empty_rows",
                Some("drop_any") => "drop_any",
                Some(_) => {
                    return Err(err(
                        ErrorCode::InvalidOption,
                        Span::default(),
                        "invalid `nulls` option",
                    ))
                }
            },
            sort_id_date: match o.sort.as_deref() {
                None | Some("date_id") => false,
                Some("id_date") => true,
                Some(_) => {
                    return Err(err(
                        ErrorCode::InvalidOption,
                        Span::default(),
                        "invalid `sort` option",
                    ))
                }
            },
            date_as_timestamp: match o.date_format.as_deref() {
                None | Some("date") => false,
                Some("timestamp") => true,
                Some(_) => {
                    return Err(err(
                        ErrorCode::InvalidOption,
                        Span::default(),
                        "invalid `date_format` option",
                    ))
                }
            },
            scale: match o.scale.as_deref() {
                None | Some("none") => None,
                Some(s) => Some(Scale::parse(s).ok_or_else(|| {
                    err(
                        ErrorCode::InvalidOption,
                        Span::default(),
                        "invalid `scale` option",
                    )
                })?),
            },
            addcols_meta: match o.addcols.as_deref() {
                None | Some("none") => false,
                Some("meta") => true,
                Some(_) => {
                    return Err(err(
                        ErrorCode::InvalidOption,
                        Span::default(),
                        "invalid `addcols` option",
                    ))
                }
            },
        })
    }

    fn check_grouped_item(&self, t: &TExpr, it: &Item) -> QResult<()> {
        let ok = match &t.node {
            Node::Xs { op, .. } => op.is_aggregate(),
            Node::Lit(_) | Node::KeyRef(_) => true,
            _ => false,
        };
        if !ok {
            return Err(err(
                ErrorCode::NonAggregateInGroup,
                it.expr.span,
                "under `group by`, items must be xs.* aggregates, constants or key aliases",
            )
            .with_hint("wrap the item in an aggregate such as `xs.avg(...)` or `xs.count(...)`"));
        }
        Ok(())
    }

    // -----------------------------------------------------------------------------------
    // Universe
    // -----------------------------------------------------------------------------------

    fn canonical_id<'s>(&self, lit: &'s str, span: Span) -> QResult<(&'static str, &'s str)> {
        let Some((prefix, body)) = lit.split_once(':') else {
            return Err(err(ErrorCode::NonCanonicalIdentifier, span, "identifier literal without a canonical prefix")
                .with_hint("prefix instruments with `FIGI:`, entities with `LEI:` or `ODI:`; resolve tickers with `sq.entities.resolve(...)` first"));
        };
        let (kind, ok) = match prefix {
            "FIGI" => ("FIGI", Figi::parse(body).is_ok()),
            "LEI" => ("LEI", Lei::parse(body).is_ok()),
            "ODI" => ("ODI", OpenDataId::parse(body).is_ok()),
            "IDX" => (
                "IDX",
                !body.is_empty() && !body.chars().any(char::is_whitespace),
            ),
            "PORT" => ("PORT", !body.is_empty()),
            _ => {
                return Err(err(
                    ErrorCode::NonCanonicalIdentifier,
                    span,
                    "unknown identifier prefix",
                )
                .with_hint("canonical prefixes: FIGI:, LEI:, ODI:, IDX:, PORT:"))
            }
        };
        if !ok {
            return Err(err(
                ErrorCode::InvalidIdentifier,
                span,
                format!("`{kind}:` literal fails validation"),
            ));
        }
        Ok((kind, body))
    }

    fn universe(&mut self, u: &UExpr, depth: u32) -> QResult<TUniverse> {
        if depth > MAX_DEPTH {
            return Err(QueryError::too_large(
                "universe expression nested deeper than 64",
                u.span,
            ));
        }
        Ok(match &u.kind {
            UKind::Ids { ids } => {
                let (mut figis, mut leis, mut odis) = (Vec::new(), Vec::new(), Vec::new());
                for id in ids {
                    match self.canonical_id(id, u.span)? {
                        ("FIGI", b) => figis.push(b.to_owned()),
                        ("LEI", b) => leis.push(b.to_owned()),
                        ("ODI", b) => odis.push(b.to_owned()),
                        _ => {
                            return Err(err(
                                ErrorCode::NonCanonicalIdentifier,
                                u.span,
                                "`ids(...)` takes FIGI:, LEI: or ODI: literals",
                            ))
                        }
                    }
                }
                if !leis.is_empty() || !odis.is_empty() {
                    self.need(DatasetId::EntityMap, u.span)?;
                }
                if ids.len() > 20_000 {
                    return Err(QueryError::too_large(
                        "more than 20,000 explicit instruments",
                        u.span,
                    ));
                }
                figis.sort();
                figis.dedup();
                TUniverse::Ids { figis, leis, odis }
            }
            UKind::Members { index } => {
                let (kind, body) = self.canonical_id(index, u.span)?;
                if kind != "IDX" {
                    return Err(err(
                        ErrorCode::NonCanonicalIdentifier,
                        u.span,
                        "`members(...)` takes an `IDX:` literal",
                    ));
                }
                self.need(DatasetId::IndexMembershipPit, u.span)?;
                TUniverse::Members {
                    index: body.to_owned(),
                }
            }
            UKind::Watchlist { name } => TUniverse::Watchlist { name: name.clone() },
            UKind::Saved { name } => {
                if self.saved_stack.contains(name) {
                    return Err(err(
                        ErrorCode::SavedUniverseUnavailable,
                        u.span,
                        "saved universes reference each other cyclically",
                    ));
                }
                let Some(text) = self.probe.saved_universes.get(name).cloned() else {
                    return Err(err(
                        ErrorCode::SavedUniverseUnavailable,
                        u.span,
                        "saved universe not available in this project",
                    ));
                };
                let parsed = parser::parse_uexpr(&text).map_err(|mut e| {
                    e.span = u.span;
                    e.message = format!("in saved universe: {}", e.message);
                    e
                })?;
                self.saved_stack.push(name.clone());
                let r = self.universe(&parsed, depth + 1);
                self.saved_stack.pop();
                r?
            }
            UKind::Screen { base, pred } => {
                let base = self.universe(base, depth + 1)?;
                let saved = self.carrier;
                self.carrier = base.carrier();
                let cx = Cx {
                    in_screen: true,
                    ..Cx::default()
                };
                self.item = ItemState::default();
                let p = self.expr(pred, &cx);
                self.carrier = saved;
                let p = p?;
                if !matches!(p.ty, Ty::Bool | Ty::Null) {
                    return Err(err(
                        ErrorCode::TypeMismatch,
                        pred.span,
                        "`screen` needs a boolean predicate",
                    ));
                }
                if self.item.dates.is_some() || self.item.freq.is_some() || self.item.has_fill {
                    return Err(err(
                        ErrorCode::UnknownParameter,
                        pred.span,
                        "per-field `dates`/`freq`/`fill` are not allowed inside `screen(...)`",
                    ));
                }
                TUniverse::Screen {
                    base: Box::new(base),
                    pred: p,
                }
            }
            UKind::Holdings { holder, at } => {
                let at = match at {
                    None => None,
                    Some(b) => {
                        let (d, kind) = resolve_bound(b, &self.anchor, u.span)?;
                        if kind == BoundKind::Absolute && d > self.anchor.date {
                            return Err(err(
                                ErrorCode::DateAfterAsOf,
                                u.span,
                                "`holdings(at=)` is after the `as_of` date",
                            ));
                        }
                        self.notes
                            .push(format!("holdings(at = {b}) resolved to {d}"));
                        Some(d)
                    }
                };
                match holder.split_once(':') {
                    Some(("ODI", body)) => {
                        if OpenDataId::parse(body).is_err() {
                            return Err(err(
                                ErrorCode::InvalidIdentifier,
                                u.span,
                                "`ODI:` literal fails validation",
                            ));
                        }
                        self.need(DatasetId::HoldingsPit, u.span)?;
                        TUniverse::HoldingsOdi {
                            holder: body.to_owned(),
                            at,
                        }
                    }
                    Some(("PORT", body)) if !body.is_empty() => {
                        self.need(DatasetId::Portfolios, u.span)?;
                        self.need(DatasetId::RawOhlcv, u.span)?;
                        TUniverse::Portfolio {
                            name: body.to_owned(),
                            at,
                        }
                    }
                    _ => {
                        return Err(err(
                            ErrorCode::InvalidHolderId,
                            u.span,
                            "`holdings(...)` takes an `ODI:` holder or a `PORT:` portfolio",
                        )
                        .with_hint(
                            "write `holdings(\"ODI:<holder>\")` or `portfolio(\"<name>\")`",
                        ))
                    }
                }
            }
            UKind::Peers { anchor, scheme } => {
                let (kind, body) = self.canonical_id(anchor, u.span)?;
                if kind != "FIGI" {
                    return Err(err(
                        ErrorCode::NonCanonicalIdentifier,
                        u.span,
                        "`peers(...)` anchors on a `FIGI:` literal",
                    ));
                }
                if scheme == "sector" {
                    self.need(DatasetId::EntityMap, u.span)?;
                    TUniverse::PeersSector {
                        anchor: body.to_owned(),
                    }
                } else if let Some(id) = scheme.strip_prefix("curated:").filter(|s| !s.is_empty()) {
                    self.need(DatasetId::Peers, u.span)?;
                    TUniverse::PeersCurated {
                        anchor: body.to_owned(),
                        scheme: id.to_owned(),
                    }
                } else {
                    return Err(err(
                        ErrorCode::ParameterTypeMismatch,
                        u.span,
                        "`scheme` is `\"sector\"` or `\"curated:<id>\"`",
                    ));
                }
            }
            UKind::All { kwargs } => {
                if kwargs.is_empty() {
                    return Err(err(
                        ErrorCode::ArityMismatch,
                        u.span,
                        "`all(...)` needs at least one argument",
                    ));
                }
                let mut out = Vec::new();
                for kw in kwargs {
                    let col: &'static str = match kw.key.as_str() {
                        "asset_class" => "asset_class",
                        "country" => "country",
                        "mic" => "mic",
                        "currency" => "currency",
                        "sector" => "sector",
                        _ => {
                            return Err(err(
                                ErrorCode::UnknownParameter,
                                u.span,
                                "unknown `all(...)` argument",
                            ))
                        }
                    };
                    for v in &kw.values {
                        let bad = match col {
                            "mic" => ExchangeMic::parse(v).is_err(),
                            "currency" => CurrencyCode::parse(v).is_err(),
                            _ => v.is_empty(),
                        };
                        if bad {
                            return Err(err(
                                ErrorCode::InvalidIdentifier,
                                u.span,
                                format!("invalid `{col}` value in `all(...)`"),
                            ));
                        }
                    }
                    out.push((col, kw.values.clone()));
                }
                self.need(DatasetId::EntityMap, u.span)?;
                TUniverse::All { kwargs: out }
            }
            UKind::Listing { base, mic } => {
                if ExchangeMic::parse(mic).is_err() {
                    return Err(err(
                        ErrorCode::InvalidIdentifier,
                        u.span,
                        "invalid MIC in `listing(...)`",
                    ));
                }
                let base = self.universe(base, depth + 1)?;
                self.need(DatasetId::EntityMap, u.span)?;
                TUniverse::Listing {
                    base: Box::new(base),
                    mic: mic.clone(),
                }
            }
            UKind::Primary { base } => {
                let base = self.universe(base, depth + 1)?;
                self.need(DatasetId::EntityMap, u.span)?;
                self.need(DatasetId::RawOhlcv, u.span)?;
                self.note_lookback(span_days(63, DUnit::B, u.span)?, u.span);
                TUniverse::Primary {
                    base: Box::new(base),
                }
            }
            UKind::Set { op, l, r } => TUniverse::Set {
                op: *op,
                l: Box::new(self.universe(l, depth + 1)?),
                r: Box::new(self.universe(r, depth + 1)?),
            },
        })
    }

    // -----------------------------------------------------------------------------------
    // Expressions
    // -----------------------------------------------------------------------------------

    fn expr(&mut self, e: &Expr, cx: &Cx) -> QResult<TExpr> {
        // Running budget (review N2/N3): typing is linear in the validated, `let`-expanded
        // AST; this cap fails fast if any rewrite ever multiplies work.
        self.typed_nodes += 1;
        if self.typed_nodes > MAX_TYPED_NODES {
            return Err(QueryError::too_large(
                "more than 60,000 typed nodes",
                e.span,
            ));
        }
        if cx.depth > MAX_DEPTH {
            return Err(QueryError::too_large(
                "expression nested deeper than 64",
                e.span,
            ));
        }
        let cx = &Cx {
            depth: cx.depth + 1,
            ..cx.clone()
        };
        Ok(match &e.kind {
            ExprKind::Int { v } => TExpr::new(Ty::I64, Node::Lit(Lit::I64(*v))),
            ExprKind::Num { v } => {
                if !v.is_finite() {
                    return Err(err(
                        ErrorCode::InvalidNumericLiteral,
                        e.span,
                        "number out of range",
                    ));
                }
                TExpr::new(Ty::F64, Node::Lit(Lit::F64(*v)))
            }
            ExprKind::Str { v } => TExpr::new(Ty::Utf8, Node::Lit(Lit::Utf8(v.clone()))),
            ExprKind::Bool { v } => TExpr::new(Ty::Bool, Node::Lit(Lit::Bool(*v))),
            ExprKind::Null => TExpr::new(Ty::Null, Node::Lit(Lit::Null)),
            ExprKind::Date { v } => {
                let d: Date = v
                    .parse()
                    .map_err(|_| err(ErrorCode::InvalidDate, e.span, "impossible calendar date"))?;
                let d = dates::check_date(d, e.span, "date literal")?;
                TExpr::new(Ty::Date, Node::Lit(Lit::Date(d)))
            }
            ExprKind::Ts { v } => {
                let ts: Timestamp = v
                    .parse()
                    .map_err(|_| err(ErrorCode::InvalidTimestamp, e.span, "malformed timestamp"))?;
                let ns = i64::try_from(ts.as_nanosecond())
                    .map_err(|_| dates::out_of_range(e.span, "timestamp literal"))?;
                dates::check_date(dates::utc_date(ts), e.span, "timestamp literal")?;
                TExpr::new(Ty::Ts, Node::Lit(Lit::Ts(ns)))
            }
            ExprKind::Fiscal { .. } => {
                return Err(err(
                    ErrorCode::ParameterTypeMismatch,
                    e.span,
                    "fiscal literals are only valid as `fiscal =` values",
                ))
            }
            ExprKind::Dur { .. } => {
                return Err(err(
                    ErrorCode::TypeMismatch,
                    e.span,
                    "a duration is only valid as a window or added to a date",
                ))
            }
            ExprKind::Enum { .. } => {
                return Err(err(
                    ErrorCode::ParameterTypeMismatch,
                    e.span,
                    "enum values are only valid in a parameter position",
                ))
            }
            ExprKind::AllWindow => {
                return Err(err(
                    ErrorCode::InvalidWindow,
                    e.span,
                    "`all` is only valid as a window argument",
                ))
            }
            ExprKind::Tuple { .. } => {
                return Err(err(
                    ErrorCode::TypeMismatch,
                    e.span,
                    "tuples are only valid as `by =` values",
                ))
            }
            ExprKind::Name { v } => self.name(v, e.span, cx)?,
            ExprKind::Call { name, args } => self.call(name, args, e.span, cx)?,
            ExprKind::Meta { base, meta } => match &base.kind {
                ExprKind::Name { v } => match catalog::field(v) {
                    Some(def) => self.field_ref(def, &[], Some(*meta), e.span, cx)?,
                    None => {
                        return Err(err(
                            ErrorCode::MetaNotApplicable,
                            e.span,
                            "metadata accessors apply only to field references",
                        ))
                    }
                },
                ExprKind::Call { name, args } => match catalog::field(name) {
                    Some(def) => self.field_ref(def, args, Some(*meta), e.span, cx)?,
                    None => {
                        return Err(err(
                            ErrorCode::MetaNotApplicable,
                            e.span,
                            "metadata accessors apply only to field references",
                        ))
                    }
                },
                _ => {
                    return Err(err(
                        ErrorCode::MetaNotApplicable,
                        e.span,
                        "metadata accessors apply only to field references",
                    ))
                }
            },
            ExprKind::Neg { e: inner } => {
                let t = self.expr(inner, cx)?;
                if !t.ty.is_num() {
                    return Err(err(
                        ErrorCode::TypeMismatch,
                        inner.span,
                        "unary `-` needs a number",
                    ));
                }
                TExpr::new(t.ty, Node::Neg(Box::new(t)))
            }
            ExprKind::Not { e: inner } => {
                let t = self.expr(inner, cx)?;
                if !matches!(t.ty, Ty::Bool | Ty::Null) {
                    return Err(err(
                        ErrorCode::TypeMismatch,
                        inner.span,
                        "`not` needs a boolean",
                    ));
                }
                TExpr::new(Ty::Bool, Node::Not(Box::new(t)))
            }
            ExprKind::Bin { op, l, r } => self.binary(*op, l, r, e.span, cx)?,
            ExprKind::In { e: x, list, neg } => {
                let t = self.expr(x, cx)?;
                let mut lits = Vec::new();
                for item in list {
                    let li = self.expr(item, cx)?;
                    let Node::Lit(lit) = li.node else {
                        return Err(err(
                            ErrorCode::InListTypeMismatch,
                            item.span,
                            "`in` lists take literals",
                        ));
                    };
                    if li.ty != Ty::Null && !li.ty.compatible(t.ty) {
                        return Err(err(
                            ErrorCode::InListTypeMismatch,
                            item.span,
                            "`in` literal type differs from the tested expression",
                        ));
                    }
                    if let Some(first) = lits.first() {
                        if lit_ty(first) != lit_ty(&lit)
                            && !(lit_ty(first).is_num() && lit_ty(&lit).is_num())
                        {
                            return Err(err(
                                ErrorCode::InListTypeMismatch,
                                item.span,
                                "`in` literals of mixed types",
                            ));
                        }
                    }
                    lits.push(lit);
                }
                TExpr::new(Ty::Bool, Node::In(Box::new(t), lits, *neg))
            }
            ExprKind::Between { e: x, lo, hi, neg } => {
                let t = self.expr(x, cx)?;
                let a = self.expr(lo, cx)?;
                let b = self.expr(hi, cx)?;
                if !t.ty.compatible(a.ty) || !t.ty.compatible(b.ty) {
                    return Err(err(
                        ErrorCode::TypeMismatch,
                        e.span,
                        "`between` bounds must match the tested type",
                    ));
                }
                TExpr::new(
                    Ty::Bool,
                    Node::Between(Box::new(t), Box::new(a), Box::new(b), *neg),
                )
            }
        })
    }

    fn name(&mut self, v: &str, span: Span, cx: &Cx) -> QResult<TExpr> {
        if !v.contains('.') {
            // Aliases (order / grouped select).
            if cx.order {
                let in_select = self.select_aliases.iter().position(|a| a == v);
                let in_keys = self.key_aliases.iter().position(|a| a == v);
                if (in_select.is_some() || in_keys.is_some()) && self.lets.contains_key(v) {
                    return Err(err(
                        ErrorCode::DuplicateParameter,
                        span,
                        "name is both a `let` binding and an output alias",
                    ));
                }
                if let Some(i) = in_select {
                    return Ok(TExpr::new(Ty::F64, Node::ItemRef(i)));
                }
                if let Some(i) = in_keys {
                    return Ok(TExpr::new(Ty::Utf8, Node::KeyRef(i)));
                }
            }
            if cx.grouped && !cx.order {
                if let Some(i) = self.key_aliases.iter().position(|a| a == v) {
                    return Ok(TExpr::new(Ty::Utf8, Node::KeyRef(i)));
                }
            }
            if let Some(bound) = self.lets.get(v).cloned() {
                if self.let_stack.iter().any(|s| s == v) {
                    return Err(err(ErrorCode::LetCycle, span, "cyclic `let` bindings"));
                }
                *self.let_uses.entry(v.to_owned()).or_insert(0) += 1;
                self.let_stack.push(v.to_owned());
                let r = self.expr(&bound, cx);
                self.let_stack.pop();
                return r.map_err(|mut e| {
                    if e.span == Span::default() {
                        e.span = span;
                    }
                    e
                });
            }
            if is_param_enum_word(v) {
                return Err(err(
                    ErrorCode::ParameterTypeMismatch,
                    span,
                    "parameter value used outside a parameter position",
                ));
            }
            if AMBIGUOUS_AGGREGATES.contains(&v) {
                return Err(err(
                    ErrorCode::AmbiguousReductionAxis,
                    span,
                    "bare aggregate with an ambiguous axis",
                )
                .with_hint(format!("write `ts.{v}(x, <window>)` or `xs.{v}(x)`")));
            }
        }
        if let Some(def) = catalog::field(v) {
            return self.field_ref(def, &[], None, span, cx);
        }
        if catalog::function(v).is_some() {
            return Err(err(
                ErrorCode::NotAField,
                span,
                "functions must be called with parentheses",
            ));
        }
        Err(unknown(v, span))
    }

    fn binary(&mut self, op: BinOp, l: &Expr, r: &Expr, span: Span, cx: &Cx) -> QResult<TExpr> {
        // Date ± DURATION.
        if matches!(op, BinOp::Add | BinOp::Sub) {
            if let ExprKind::Dur { n, unit } = &r.kind {
                let lt = self.expr(l, cx)?;
                if lt.ty != Ty::Date {
                    return Err(err(
                        ErrorCode::TypeMismatch,
                        span,
                        "durations can only be added to or subtracted from dates",
                    ));
                }
                check_duration(i64::from(*n), *unit, r.span)?;
                let n = if op == BinOp::Sub {
                    -i64::from(*n)
                } else {
                    i64::from(*n)
                };
                return Ok(TExpr::new(
                    Ty::Date,
                    Node::DateShift(Box::new(lt), n, *unit),
                ));
            }
        }
        let a = self.expr(l, cx)?;
        let b = self.expr(r, cx)?;
        let ty = match op {
            BinOp::Add | BinOp::Sub | BinOp::Mul => {
                if a.ty == Ty::Date && b.ty == Ty::Date && op == BinOp::Sub {
                    return Err(err(
                        ErrorCode::TypeMismatch,
                        span,
                        "date - date is not an operator",
                    )
                    .with_hint("use `days_between(a, b)`"));
                }
                if !(a.ty.is_num() || a.ty == Ty::Null) || !(b.ty.is_num() || b.ty == Ty::Null) {
                    return Err(err(
                        ErrorCode::TypeMismatch,
                        span,
                        format!("`{}` needs numbers", op.as_str()),
                    ));
                }
                if a.ty == Ty::I64 && b.ty == Ty::I64 {
                    Ty::I64
                } else {
                    Ty::F64
                }
            }
            BinOp::Div | BinOp::Pow => {
                if !(a.ty.is_num() || a.ty == Ty::Null) || !(b.ty.is_num() || b.ty == Ty::Null) {
                    return Err(err(
                        ErrorCode::TypeMismatch,
                        span,
                        format!("`{}` needs numbers", op.as_str()),
                    ));
                }
                Ty::F64
            }
            BinOp::Eq | BinOp::Ne | BinOp::Lt | BinOp::Le | BinOp::Gt | BinOp::Ge => {
                if !a.ty.compatible(b.ty) {
                    return Err(err(
                        ErrorCode::TypeMismatch,
                        span,
                        format!("cannot compare {} with {}", a.ty.name(), b.ty.name()),
                    ));
                }
                Ty::Bool
            }
            BinOp::And | BinOp::Or => {
                if !matches!(a.ty, Ty::Bool | Ty::Null) || !matches!(b.ty, Ty::Bool | Ty::Null) {
                    return Err(err(
                        ErrorCode::TypeMismatch,
                        span,
                        format!("`{}` needs booleans", op.as_str()),
                    ));
                }
                Ty::Bool
            }
        };
        Ok(TExpr::new(ty, Node::Bin(op, Box::new(a), Box::new(b))))
    }

    // -----------------------------------------------------------------------------------
    // Calls
    // -----------------------------------------------------------------------------------

    fn call(&mut self, name: &str, args: &[Arg], span: Span, cx: &Cx) -> QResult<TExpr> {
        if let Some(def) = catalog::field(name) {
            return self.field_ref(def, args, None, span, cx);
        }
        if AMBIGUOUS_AGGREGATES.contains(&name) {
            return Err(err(
                ErrorCode::AmbiguousReductionAxis,
                span,
                "bare aggregate with an ambiguous axis",
            )
            .with_hint(format!("write `ts.{name}(x, <window>)` or `xs.{name}(x)`")));
        }
        let Some(fdef) = catalog::function(name) else {
            if catalog::RESERVED_NAMESPACES
                .iter()
                .any(|ns| name.starts_with(&format!("{ns}.")))
            {
                return Err(err(
                    ErrorCode::UnknownFunction,
                    span,
                    "this namespace is reserved for a later amendment",
                ));
            }
            return Err(unknown(name, span));
        };
        // Aliases resolve through the registry.
        let fdef: &'static FunctionDef = match fdef.alias_of {
            Some(t) => catalog::function(t).ok_or_else(|| unknown(name, span))?,
            None => fdef,
        };
        if matches!(
            fdef.axis,
            catalog::Axis::Universe
                | catalog::Axis::Stage
                | catalog::Axis::OutputOption
                | catalog::Axis::Meta
        ) {
            return Err(err(
                ErrorCode::TypeMismatch,
                span,
                "universe constructors, stages and options are not expressions",
            ));
        }
        let Some(b) = builtin(fdef.name) else {
            return Err(unknown(name, span));
        };
        let bound = bind_args(
            fdef,
            args,
            span,
            matches!(
                b,
                Builtin::TsCum(_)
                    | Builtin::TsLag
                    | Builtin::TsDiff
                    | Builtin::TsPctChange
                    | Builtin::TsCumret
                    | Builtin::TsEwm
            ),
        )?;
        let arg_cx = Cx {
            in_fn_arg: true,
            ..cx.clone()
        };
        match b {
            Builtin::TsWin(n) => self.ts_win(n, fdef, &bound, span, &arg_cx),
            Builtin::Rolling => Err(err(
                ErrorCode::ArityMismatch,
                span,
                "`rolling` must be canonicalised by the parser",
            )),
            Builtin::TsCum(n) => {
                let x = self.num_arg(&bound, 0, &arg_cx, span)?;
                let op = match n {
                    "ts.cumsum" => CumOp::Sum,
                    "ts.cumprod" => CumOp::Prod,
                    "ts.cummax" => CumOp::Max,
                    _ => CumOp::Min,
                };
                Ok(TExpr::new(
                    Ty::F64,
                    Node::Cum {
                        op,
                        arg: Box::new(x),
                    },
                ))
            }
            Builtin::TsCumret => {
                let x = match bound.first().and_then(Option::as_ref) {
                    Some(_) => self.num_arg(&bound, 0, &arg_cx, span)?,
                    None => self.default_field("px.return", span, &arg_cx)?,
                };
                Ok(TExpr::new(
                    Ty::F64,
                    Node::Cum {
                        op: CumOp::Ret,
                        arg: Box::new(x),
                    },
                ))
            }
            Builtin::TsEwm => {
                let x = self.num_arg(&bound, 0, &arg_cx, span)?;
                let hl = int_arg(&bound, 1, span, 1, MAX_STEPS)?;
                let decay = 0.5f64.powf(1.0 / hl as f64);
                Ok(TExpr::new(
                    Ty::F64,
                    Node::Cum {
                        op: CumOp::Ewm(decay),
                        arg: Box::new(x),
                    },
                ))
            }
            Builtin::TsLag => {
                let n = int_arg(&bound, 1, span, 1, MAX_STEPS)?;
                let cxl = self.lag_cx(&arg_cx, n, span)?;
                let x = self.any_arg(&bound, 0, &cxl, span)?;
                Ok(TExpr::new(
                    x.ty,
                    Node::Lag {
                        arg: Box::new(x),
                        n,
                        own_cut: true,
                    },
                ))
            }
            Builtin::TsDiff | Builtin::TsPctChange => {
                let n = opt_int_arg(&bound, 1, span, 1, MAX_STEPS)?.unwrap_or(1);
                let cxl = self.lag_cx(&arg_cx, n, span)?;
                let x = self.num_arg(&bound, 0, &cxl, span)?;
                // `x` is held once (A1-r2 review N2): no subtree is cloned per use.
                Ok(TExpr::new(
                    Ty::F64,
                    Node::Delta {
                        kind: if b == Builtin::TsDiff {
                            DeltaKind::Diff
                        } else {
                            DeltaKind::Ratio
                        },
                        arg: Box::new(x),
                        n,
                        own_cut: true,
                    },
                ))
            }
            Builtin::TsRet => {
                let n = int_arg(&bound, 0, span, 1, MAX_STEPS)?;
                let cxl = self.lag_cx(&arg_cx, n, span)?;
                let x = match bound.get(1).and_then(Option::as_ref) {
                    Some(_) => self.num_arg(&bound, 1, &cxl, span)?,
                    None => self.default_field("px.close", span, &cxl)?,
                };
                Ok(TExpr::new(
                    Ty::F64,
                    Node::Delta {
                        kind: DeltaKind::Ratio,
                        arg: Box::new(x),
                        n,
                        own_cut: false,
                    },
                ))
            }
            Builtin::Xs(n) => self.xs(n, &bound, span, cx, &arg_cx),
            Builtin::Of => {
                let id_sp = bound
                    .first()
                    .and_then(Option::as_ref)
                    .map_or(span, Bound::span);
                let id = bound
                    .first()
                    .and_then(Option::as_ref)
                    .and_then(|b| b.expr())
                    .and_then(|e| match &e.kind {
                        ExprKind::Str { v } => Some(v.clone()),
                        _ => None,
                    })
                    .ok_or_else(|| {
                        err(
                            ErrorCode::LookupRequiresInstrument,
                            id_sp,
                            "`of` needs a `\"FIGI:...\"` literal",
                        )
                    })?;
                let figi = match id.split_once(':') {
                    Some(("FIGI", body)) => {
                        if Figi::parse(body).is_err() {
                            return Err(err(
                                ErrorCode::InvalidIdentifier,
                                id_sp,
                                "`FIGI:` literal fails validation",
                            ));
                        }
                        body.to_owned()
                    }
                    _ => {
                        return Err(err(
                            ErrorCode::LookupRequiresInstrument,
                            id_sp,
                            "`of` looks up a single instrument: use a `FIGI:` literal",
                        )
                        .with_hint(
                            "entities (`ODI:`, `LEI:`) have several instruments; pick one FIGI",
                        ))
                    }
                };
                self.lookups.insert(figi.clone());
                let ocx = Cx {
                    in_of: true,
                    ..arg_cx.clone()
                };
                let x = self.any_arg(&bound, 1, &ocx, span)?;
                Ok(TExpr::new(
                    x.ty,
                    Node::Of {
                        figi,
                        arg: Box::new(x),
                    },
                ))
            }
            Builtin::EvalDate => Ok(TExpr::new(Ty::Date, Node::EvalDate)),
            Builtin::Scalar(f) => self.scalar(f, &bound, span, &arg_cx),
        }
    }

    fn lag_cx(&mut self, cx: &Cx, n: i64, span: Span) -> QResult<Cx> {
        let mut c = cx.clone();
        let steps = usize::try_from(n)
            .map_err(|_| err(ErrorCode::InvalidInteger, span, "step count out of range"))?;
        c.lag_steps = c
            .lag_steps
            .checked_add(steps)
            .ok_or_else(|| err(ErrorCode::InvalidInteger, span, "step count out of range"))?;
        let unit = if cx.in_window {
            DUnit::B
        } else {
            self.step_unit(self.main_freq)
        };
        c.lookback = add_days_checked(c.lookback, span_days(n, unit, span)?, span)?;
        self.note_lookback(c.lookback, span);
        if !cx.in_window {
            self.item.prefix = self.item.prefix.max(c.lag_steps);
        }
        Ok(c)
    }

    fn default_field(&mut self, id: &str, span: Span, cx: &Cx) -> QResult<TExpr> {
        let def = catalog::field(id).ok_or_else(|| unknown(id, span))?;
        self.field_ref(def, &[], None, span, cx)
    }

    fn num_arg(
        &mut self,
        b: &[Option<Bound<'_>>],
        i: usize,
        cx: &Cx,
        span: Span,
    ) -> QResult<TExpr> {
        let t = self.any_arg(b, i, cx, span)?;
        if !(t.ty.is_num() || t.ty == Ty::Null) {
            let sp = b.get(i).and_then(Option::as_ref).map_or(span, Bound::span);
            return Err(err(
                ErrorCode::TypeMismatch,
                sp,
                "this argument must be numeric",
            ));
        }
        Ok(t)
    }

    fn any_arg(
        &mut self,
        b: &[Option<Bound<'_>>],
        i: usize,
        cx: &Cx,
        span: Span,
    ) -> QResult<TExpr> {
        let Some(bv) = b.get(i).and_then(Option::as_ref) else {
            return Err(err(ErrorCode::ArityMismatch, span, "missing argument"));
        };
        let Some(e) = bv.expr() else {
            return Err(err(
                ErrorCode::ParameterTypeMismatch,
                bv.span(),
                "expected an expression",
            ));
        };
        let t = self.expr(e, cx)?;
        if cx.in_fn_arg && self.item_multi_here(&t) {
            return Err(err(
                ErrorCode::MultiPeriodNotAllowedHere,
                e.span,
                "a period range is not allowed inside a function argument",
            )
            .with_hint(
                "select the multi-period field directly; apply functions to single periods",
            ));
        }
        Ok(t)
    }

    fn item_multi_here(&self, t: &TExpr) -> bool {
        t.any(&|x| match &x.node {
            Node::Field(f) => match &f.spec {
                LeafSpec::Fund { sel, .. } | LeafSpec::Est { sel, .. } => sel.is_multi(),
                _ => false,
            },
            _ => false,
        })
    }

    fn window(&mut self, b: &[Option<Bound<'_>>], i: usize, span: Span) -> QResult<(Window, i64)> {
        let Some(bv) = b.get(i).and_then(Option::as_ref) else {
            return Err(err(
                ErrorCode::ArityMismatch,
                span,
                "missing window argument",
            ));
        };
        let sp = bv.span();
        let (n, unit) = match (bv, bv.expr()) {
            (_, Some(e)) => match &e.kind {
                ExprKind::Dur { n, unit } => (i64::from(*n), *unit),
                ExprKind::AllWindow => return Ok((Window::All, 0)),
                _ => {
                    return Err(err(
                        ErrorCode::ParameterTypeMismatch,
                        sp,
                        "a window is a duration (`20B`, `3M`, `1Y`) or `all`",
                    ))
                }
            },
            (
                Bound::P(PValue::Bound {
                    b: DBound::Rel { n, unit },
                    ..
                }),
                None,
            ) if *n > 0 => (*n, *unit),
            _ => {
                return Err(err(
                    ErrorCode::ParameterTypeMismatch,
                    sp,
                    "a window is a duration or `all`",
                ))
            }
        };
        check_duration(n, unit, sp)?;
        let days = span_days(n, unit, sp)?;
        Ok((
            if unit == DUnit::B {
                Window::Weekdays(n)
            } else {
                Window::Span(n, unit)
            },
            days,
        ))
    }

    fn ts_win(
        &mut self,
        name: &'static str,
        fdef: &FunctionDef,
        b: &[Option<Bound<'_>>],
        span: Span,
        cx: &Cx,
    ) -> QResult<TExpr> {
        let pair = matches!(
            name,
            "ts.corr" | "ts.cov" | "ts.beta" | "ts.alpha" | "ts.rsq"
        );
        let quant = name == "ts.quantile";
        let w_idx = if pair || quant { 2 } else { 1 };
        let (win, days) = self.window(b, w_idx, span)?;
        let mut wcx = cx.clone();
        wcx.in_window = true;
        wcx.lookback = add_days_checked(wcx.lookback, days, span)?;
        self.note_lookback(wcx.lookback, span);
        let op = match name {
            "ts.avg" => TsOp::Avg,
            "ts.sum" => TsOp::Sum,
            "ts.min" => TsOp::Min,
            "ts.max" => TsOp::Max,
            "ts.median" => TsOp::Median,
            "ts.std" => TsOp::Std,
            "ts.var" => TsOp::Var,
            "ts.skew" => TsOp::Skew,
            "ts.kurt" => TsOp::Kurt,
            "ts.quantile" => TsOp::Quantile(f64_arg(b, 1, span, 0.0, 1.0, true)?),
            "ts.first" => TsOp::First,
            "ts.last" => TsOp::Last,
            "ts.count" => TsOp::Count,
            "ts.product" => TsOp::Product,
            "ts.cagr" => TsOp::Cagr,
            "ts.corr" => TsOp::Corr,
            "ts.cov" => TsOp::Cov,
            "ts.beta" => TsOp::Beta,
            "ts.alpha" => TsOp::Alpha,
            _ => TsOp::Rsq,
        };
        let any_arg = matches!(op, TsOp::First | TsOp::Last | TsOp::Count);
        let mut args = Vec::new();
        let x = if any_arg {
            self.any_arg(b, 0, &wcx, span)?
        } else {
            self.num_arg(b, 0, &wcx, span)?
        };
        let ty = match op {
            TsOp::First | TsOp::Last => x.ty,
            TsOp::Count => Ty::I64,
            _ => Ty::F64,
        };
        args.push(x);
        if pair {
            args.push(self.num_arg(b, 1, &wcx, span)?);
        }
        let mo_idx = fdef.params.iter().position(|p| p.name == "min_obs");
        let default_mo = match op {
            TsOp::Std
            | TsOp::Var
            | TsOp::Corr
            | TsOp::Cov
            | TsOp::Beta
            | TsOp::Alpha
            | TsOp::Rsq => 2,
            TsOp::Skew => 3,
            TsOp::Kurt => 4,
            _ => 1,
        };
        let min_obs = match mo_idx {
            Some(i) => opt_int_arg(b, i, span, 1, 100_000)?.unwrap_or(default_mo),
            None => default_mo,
        };
        Ok(TExpr::new(
            ty,
            Node::TsWin {
                op,
                args,
                win,
                min_obs,
            },
        ))
    }

    fn xs(
        &mut self,
        name: &'static str,
        b: &[Option<Bound<'_>>],
        span: Span,
        cx: &Cx,
        arg_cx: &Cx,
    ) -> QResult<TExpr> {
        if cx.in_window || cx.lag_steps > 0 {
            let note = "xs.* inside a ts.* window or step function ranges over the universe membership valid at each observation date t, as known at the cut-off of d".to_owned();
            if !self.notes.contains(&note) {
                self.notes.push(note);
            }
        }
        if cx.in_of {
            return Err(err(
                ErrorCode::CrossSectionInsideLookup,
                span,
                "`xs.*` cannot be used inside `of(...)`",
            )
            .with_hint("`of` evaluates a single instrument; compute cross-sections outside it"));
        }
        let mut idx_by = 1usize;
        let op = match name {
            "xs.rank" => XsOp::Rank,
            "xs.pct_rank" => XsOp::PctRank,
            "xs.zscore" => XsOp::Zscore,
            "xs.demean" => XsOp::Demean,
            "xs.winsorize" => {
                idx_by = 2;
                let p = f64_arg(b, 1, span, 0.0, 0.5, false)?;
                XsOp::Winsorize(p)
            }
            "xs.bucket" => {
                idx_by = 2;
                XsOp::Bucket(int_arg(b, 1, span, 2, MAX_BUCKETS)?)
            }
            "xs.neutralize" => XsOp::Neutralize,
            "xs.top" => {
                idx_by = 2;
                XsOp::Top(int_arg(b, 1, span, 1, MAX_TOP)?)
            }
            "xs.bottom" => {
                idx_by = 2;
                XsOp::Bottom(int_arg(b, 1, span, 1, MAX_TOP)?)
            }
            "xs.avg" => XsOp::Avg,
            "xs.sum" => XsOp::Sum,
            "xs.median" => XsOp::Median,
            "xs.min" => XsOp::Min,
            "xs.max" => XsOp::Max,
            "xs.std" => XsOp::Std,
            "xs.var" => XsOp::Var,
            "xs.skew" => XsOp::Skew,
            "xs.kurt" => XsOp::Kurt,
            "xs.count" => XsOp::Count,
            "xs.quantile" => {
                idx_by = 2;
                XsOp::Quantile(f64_arg(b, 1, span, 0.0, 1.0, true)?)
            }
            "xs.wavg" => {
                idx_by = 2;
                XsOp::Wavg
            }
            "xs.corr" => {
                idx_by = 2;
                XsOp::Corr
            }
            _ => {
                idx_by = 2;
                XsOp::Cov
            }
        };
        let mut args = Vec::new();
        let x = if op == XsOp::Count {
            self.any_arg(b, 0, arg_cx, span)?
        } else {
            self.num_arg(b, 0, arg_cx, span)?
        };
        args.push(x);
        if matches!(op, XsOp::Wavg | XsOp::Corr | XsOp::Cov) {
            args.push(self.num_arg(b, 1, arg_cx, span)?);
        }
        let mut by = Vec::new();
        if let Some(bv) = b.get(idx_by).and_then(Option::as_ref) {
            if cx.grouped && op.is_aggregate() {
                return Err(err(
                    ErrorCode::ByInsideGroup,
                    bv.span(),
                    "aggregates under `group by` take no `by =`",
                )
                .with_hint("the groups come from the `group by` keys"));
            }
            let Some(e) = bv.expr() else {
                return Err(err(
                    ErrorCode::ParameterTypeMismatch,
                    bv.span(),
                    "`by` takes a key or a tuple of keys",
                ));
            };
            let exprs: Vec<&Expr> = match &e.kind {
                ExprKind::Tuple { items } => items.iter().collect(),
                _ => vec![e],
            };
            if exprs.len() > MAX_GROUP_KEYS {
                return Err(QueryError::too_large("more than 8 `by` keys", e.span));
            }
            for k in exprs {
                by.push(self.expr(k, arg_cx)?);
            }
        } else if op == XsOp::Neutralize {
            return Err(err(
                ErrorCode::ArityMismatch,
                span,
                "`xs.neutralize` needs `by =`",
            ));
        }
        let ty = match op {
            XsOp::Bucket(_) | XsOp::Count => Ty::I64,
            XsOp::Top(_) | XsOp::Bottom(_) => Ty::Bool,
            _ => Ty::F64,
        };
        Ok(TExpr::new(ty, Node::Xs { op, args, by }))
    }

    fn scalar(
        &mut self,
        f: ScalarFn,
        b: &[Option<Bound<'_>>],
        span: Span,
        cx: &Cx,
    ) -> QResult<TExpr> {
        let mut args: Vec<TExpr> = Vec::new();
        for i in 0..b.len() {
            if b[i].is_some() {
                args.push(self.any_arg(b, i, cx, span)?);
            }
        }
        let need = |args: &[TExpr], i: usize, ok: &dyn Fn(Ty) -> bool, what: &str| -> QResult<()> {
            match args.get(i) {
                Some(a) if ok(a.ty) || a.ty == Ty::Null => Ok(()),
                Some(_) => Err(err(
                    ErrorCode::TypeMismatch,
                    b.get(i).and_then(Option::as_ref).map_or(span, Bound::span),
                    format!("argument must be {what}"),
                )),
                None => Err(err(ErrorCode::ArityMismatch, span, "missing argument")),
            }
        };
        let num = |t: Ty| t.is_num();
        let utf8 = |t: Ty| t == Ty::Utf8;
        let date = |t: Ty| t == Ty::Date;
        let ty = match f {
            ScalarFn::Abs
            | ScalarFn::Sign
            | ScalarFn::Sqrt
            | ScalarFn::Exp
            | ScalarFn::Ln
            | ScalarFn::Log10
            | ScalarFn::Ceil
            | ScalarFn::Floor => {
                need(&args, 0, &num, "numeric")?;
                Ty::F64
            }
            ScalarFn::Round => {
                need(&args, 0, &num, "numeric")?;
                if let Some(d) = args.get(1) {
                    if !matches!(d.node, Node::Lit(Lit::I64(_))) {
                        return Err(err(
                            ErrorCode::ParameterTypeMismatch,
                            span,
                            "`digits` must be an integer literal",
                        ));
                    }
                }
                Ty::F64
            }
            ScalarFn::Mod | ScalarFn::Pow => {
                need(&args, 0, &num, "numeric")?;
                need(&args, 1, &num, "numeric")?;
                Ty::F64
            }
            ScalarFn::Clip => {
                for i in 0..3 {
                    need(&args, i, &num, "numeric")?;
                }
                Ty::F64
            }
            ScalarFn::Least | ScalarFn::Greatest => {
                for i in 0..args.len() {
                    need(&args, i, &num, "numeric")?;
                }
                if args.len() < 2 {
                    return Err(err(
                        ErrorCode::ArityMismatch,
                        span,
                        "needs at least two arguments",
                    ));
                }
                Ty::F64
            }
            ScalarFn::Coalesce => {
                if args.len() < 2 {
                    return Err(err(
                        ErrorCode::ArityMismatch,
                        span,
                        "needs at least two arguments",
                    ));
                }
                let first = args
                    .iter()
                    .map(|a| a.ty)
                    .find(|t| *t != Ty::Null)
                    .unwrap_or(Ty::Null);
                for a in &args {
                    if !a.ty.compatible(first) {
                        return Err(err(
                            ErrorCode::TypeMismatch,
                            span,
                            "`coalesce` arguments must share a type",
                        ));
                    }
                }
                if args.iter().any(|a| a.ty == Ty::F64) && first.is_num() {
                    Ty::F64
                } else {
                    first
                }
            }
            ScalarFn::IfElse => {
                need(&args, 0, &|t| t == Ty::Bool, "boolean")?;
                let (a, c) = (
                    args.get(1).map_or(Ty::Null, |x| x.ty),
                    args.get(2).map_or(Ty::Null, |x| x.ty),
                );
                if args.len() != 3 {
                    return Err(err(ErrorCode::ArityMismatch, span, "`if_else(cond, a, b)`"));
                }
                if !a.compatible(c) {
                    return Err(err(
                        ErrorCode::TypeMismatch,
                        span,
                        "`if_else` branches must share a type",
                    ));
                }
                if a == Ty::Null {
                    c
                } else if a.is_num() && c == Ty::F64 {
                    Ty::F64
                } else {
                    a
                }
            }
            ScalarFn::IsNull => Ty::Bool,
            ScalarFn::Lower | ScalarFn::Upper => {
                need(&args, 0, &utf8, "text")?;
                Ty::Utf8
            }
            ScalarFn::Len => {
                need(&args, 0, &utf8, "text")?;
                Ty::I64
            }
            ScalarFn::Contains | ScalarFn::StartsWith | ScalarFn::EndsWith => {
                need(&args, 0, &utf8, "text")?;
                need(&args, 1, &utf8, "text")?;
                Ty::Bool
            }
            ScalarFn::Concat => {
                for i in 0..args.len() {
                    need(&args, i, &utf8, "text")?;
                }
                Ty::Utf8
            }
            ScalarFn::Year
            | ScalarFn::Quarter
            | ScalarFn::Month
            | ScalarFn::Day
            | ScalarFn::Weekday => {
                need(&args, 0, &date, "a date")?;
                Ty::I64
            }
            ScalarFn::DaysBetween => {
                need(&args, 0, &date, "a date")?;
                need(&args, 1, &date, "a date")?;
                Ty::I64
            }
        };
        Ok(TExpr::new(ty, Node::Call(f, args)))
    }

    // -----------------------------------------------------------------------------------
    // Fields
    // -----------------------------------------------------------------------------------

    fn field_ref(
        &mut self,
        def: &'static FieldDef,
        args: &[Arg],
        meta: Option<MetaKind>,
        span: Span,
        cx: &Cx,
    ) -> QResult<TExpr> {
        if let Some(m) = meta {
            if !def.meta.contains(&m) {
                return Err(err(
                    ErrorCode::MetaNotApplicable,
                    span,
                    format!("field `{}` has no `.{}` accessor", def.id, m.as_str()),
                )
                .with_hint(if def.meta.is_empty() {
                    "this field carries no metadata accessors".to_owned()
                } else {
                    format!(
                        "legal accessors: {}",
                        def.meta
                            .iter()
                            .map(|m| format!(".{}", m.as_str()))
                            .collect::<Vec<_>>()
                            .join(", ")
                    )
                }));
            }
        }
        // Collect parameters.
        let mut positional: Vec<&Expr> = Vec::new();
        let mut named: BTreeMap<&str, (&PValue, Span)> = BTreeMap::new();
        for a in args {
            match a {
                Arg::Pos { e } => positional.push(e),
                Arg::Named { name, v, span: psp } => {
                    if def.param(name).is_none() && !COMMON_PARAMS.iter().any(|p| p.name == name) {
                        let legal: Vec<&str> = def
                            .params
                            .iter()
                            .chain(COMMON_PARAMS)
                            .map(|p| p.name)
                            .collect();
                        return Err(err(
                            ErrorCode::UnknownParameter,
                            *psp,
                            format!("`{}` has no parameter `{name}`", def.id),
                        )
                        .with_hint(format!("parameters: {}", legal.join(", "))));
                    }
                    if named
                        .insert(name.as_str(), (v, psp.join(v.span())))
                        .is_some()
                    {
                        return Err(err(
                            ErrorCode::DuplicateParameter,
                            *psp,
                            format!("parameter `{name}` given twice"),
                        ));
                    }
                }
            }
        }
        if named.len() > MAX_FIELD_PARAMS {
            return Err(QueryError::too_large(
                "more than 12 parameters in one field call",
                span,
            ));
        }
        let pos_defs: Vec<_> = def
            .params
            .iter()
            .filter(|p| p.positional.is_some())
            .collect();
        if positional.len() != pos_defs.len() {
            return Err(err(
                ErrorCode::ArityMismatch,
                span,
                format!(
                    "`{}` takes {} positional argument(s)",
                    def.id,
                    pos_defs.len()
                ),
            ));
        }
        if cx.in_of && def.kind == FieldKind::Member {
            return Err(err(
                ErrorCode::MemberAttributeUnavailable,
                span,
                "`member.*` cannot be used inside `of(...)`",
            ));
        }
        // Common params.
        let mut fill: Option<u32> = None;
        let mut fx_to: Option<String> = cx.currency.clone();
        let mut mask: Option<(Date, Date)> = None;
        let mut scale: Option<Scale> = None;
        if let Some((pv, psp)) = named.get("dates") {
            let (lo, hi) = self.field_dates(pv, *psp)?;
            if cx.in_window {
                mask = Some((lo, hi));
            } else if cx.in_screen || cx.grouped {
                return Err(err(
                    ErrorCode::UnknownParameter,
                    *psp,
                    "per-field `dates` is not allowed in `screen(...)` or grouped items",
                ));
            } else {
                match &self.item.dates {
                    Some((r, _)) if *r != (lo, hi) => {
                        return Err(err(
                            ErrorCode::ConflictingItemCalendars,
                            *psp,
                            "fields of one item use different per-field `dates`",
                        ))
                    }
                    _ => self.item.dates = Some(((lo, hi), *psp)),
                }
                self.notes
                    .push(format!("{}(dates = ...) resolved to {lo}..{hi}", def.id));
            }
        }
        if let Some((pv, psp)) = named.get("freq") {
            let f = word_of(pv).and_then(Freq::parse).ok_or_else(|| {
                err(
                    ErrorCode::ParameterTypeMismatch,
                    *psp,
                    "`freq` is one of D, W, M, Q, Y",
                )
            })?;
            if cx.in_window {
                self.notes.push(format!(
                    "{}(freq = {}) ignored inside a ts.* window (base weekday calendar)",
                    def.id,
                    f.as_str()
                ));
            } else if cx.in_screen || cx.grouped {
                return Err(err(
                    ErrorCode::UnknownParameter,
                    *psp,
                    "per-field `freq` is not allowed in `screen(...)` or grouped items",
                ));
            } else {
                match &self.item.freq {
                    Some((g, _)) if *g != f => {
                        return Err(err(
                            ErrorCode::ConflictingItemCalendars,
                            *psp,
                            "fields of one item use different per-field `freq`",
                        ))
                    }
                    _ => self.item.freq = Some((f, *psp)),
                }
            }
        }
        if let Some((pv, psp)) = named.get("fill") {
            let PValue::Fill { f, .. } = pv else {
                return Err(err(
                    ErrorCode::ParameterTypeMismatch,
                    *psp,
                    "`fill` is `none`, `prev` or `prev(n)`",
                ));
            };
            if let Fill::Prev(n) = f {
                check_prev(*n, *psp)?;
                if cx.in_screen || cx.grouped {
                    return Err(err(
                        ErrorCode::UnknownParameter,
                        *psp,
                        "per-field `fill` is not allowed in `screen(...)` or grouped items",
                    ));
                }
                fill = Some(*n);
                self.item.has_fill = true;
                let unit = if cx.in_window {
                    DUnit::B
                } else {
                    self.step_unit(self.item.freq.map_or(self.main_freq, |x| x.0))
                };
                let days = span_days(i64::from(*n), unit, *psp)?;
                let lb = add_days_checked(cx.lookback, days, *psp)?;
                self.note_lookback(lb, *psp);
                if !cx.in_window {
                    self.item.prefix = self.item.prefix.max(cx.lag_steps + *n as usize);
                }
            }
        }
        if let Some((pv, psp)) = named.get("currency") {
            let c = str_of(pv).ok_or_else(|| {
                err(
                    ErrorCode::ParameterTypeMismatch,
                    *psp,
                    "`currency` takes an ISO code string",
                )
            })?;
            if CurrencyCode::parse(c).is_err() {
                return Err(err(
                    ErrorCode::InvalidIdentifier,
                    *psp,
                    "invalid ISO currency code",
                ));
            }
            if !def.is_monetary() {
                return Err(err(
                    ErrorCode::CurrencyNotApplicable,
                    *psp,
                    format!("`{}` is not monetary (unit `{}`)", def.id, def.unit),
                ));
            }
            fx_to = Some(c.to_owned());
        }
        if let Some((pv, psp)) = named.get("scale") {
            let s = word_of(pv).and_then(Scale::parse).ok_or_else(|| {
                err(
                    ErrorCode::ParameterTypeMismatch,
                    *psp,
                    "`scale` is one of k, m, bn, tn",
                )
            })?;
            if !def.is_scalable() {
                return Err(err(
                    ErrorCode::ScaleNotApplicable,
                    *psp,
                    format!(
                        "`scale` applies to currency/shares units, not `{}`",
                        def.unit
                    ),
                ));
            }
            scale = Some(s);
        }
        if fx_to.is_some() && def.is_monetary() && def.kind != FieldKind::Derived {
            if !self.probe.has(DatasetId::EntityMap) {
                if named.contains_key("currency") {
                    return Err(QueryError::dataset_unavailable(DatasetId::EntityMap, span)
                        .with_hint("per-field `currency` converts with FX instruments resolved through entity_map"));
                }
                let mut e = err(
                    ErrorCode::CurrencyConversionUnavailable,
                    span,
                    "the `as_of ... currency` option needs FX instruments from `entity_map`",
                );
                e.dataset = Some(DatasetId::EntityMap);
                return Err(e);
            }
            self.need(DatasetId::EntityMap, span)?;
            self.need(DatasetId::RawOhlcv, span)?;
        }
        if !def.is_monetary() {
            fx_to = None;
        }
        // Derived fields: inline the derivation.
        if def.kind == FieldKind::Derived {
            let Some(src) = &def.derivation else {
                return Err(err(
                    ErrorCode::CatalogUnavailable,
                    span,
                    "derived field without derivation",
                ));
            };
            let parsed = parser::parse_expr(src).map_err(|mut e| {
                e.span = span;
                e
            })?;
            let dcx = Cx {
                currency: fx_to.clone(),
                ..cx.clone()
            };
            let had_adjust = self.needs_adjust.is_some();
            let mut t = self.expr(&parsed, &dcx).map_err(|mut e| {
                e.span = span;
                e
            })?;
            if !had_adjust && self.needs_adjust.is_some() {
                // Derivation spans point into catalog text; report the user's field reference.
                self.needs_adjust = Some(span);
            }
            if let Some(n) = fill {
                let ty = t.ty;
                t = TExpr::new(
                    ty,
                    Node::Fill {
                        arg: Box::new(t),
                        steps: n,
                    },
                );
            }
            if let Some(s) = scale {
                t = TExpr::new(
                    Ty::F64,
                    Node::Bin(
                        BinOp::Div,
                        Box::new(t),
                        Box::new(TExpr::new(Ty::F64, Node::Lit(Lit::F64(s.divisor())))),
                    ),
                );
            }
            return Ok(t);
        }
        if def.kind == FieldKind::Member {
            let col: &'static str = match def.column.as_deref() {
                Some("weight") => "weight",
                Some("quantity") => "quantity",
                Some("market_value") => "market_value",
                Some("rank") => "rank",
                _ => {
                    return Err(err(
                        ErrorCode::CatalogUnavailable,
                        span,
                        "member field without column",
                    ))
                }
            };
            match self.carrier {
                Some(c) if c.has(col) => {}
                _ => {
                    return Err(err(ErrorCode::MemberAttributeUnavailable, span, format!("`{}` needs a single carrying universe", def.id))
                        .with_hint("member.* works when the universe is one holdings/portfolio/curated-peers term, optionally inside screen(...)"))
                }
            }
            let mut t = TExpr::new(value_type_ty(def.value_type), Node::Member(col));
            if let Some(n) = fill {
                let ty = t.ty;
                t = TExpr::new(
                    ty,
                    Node::Fill {
                        arg: Box::new(t),
                        steps: n,
                    },
                );
            }
            if let Some(s) = scale {
                t = TExpr::new(
                    Ty::F64,
                    Node::Bin(
                        BinOp::Div,
                        Box::new(t),
                        Box::new(TExpr::new(Ty::F64, Node::Lit(Lit::F64(s.divisor())))),
                    ),
                );
            }
            return Ok(t);
        }
        // Dataset gating.
        if let Some(d) = def.dataset {
            self.need(d, span)?;
        }
        let spec = self.leaf_spec(def, &positional, &named, span, cx)?;
        if def.adjustment_sensitive && self.needs_adjust.is_none() {
            self.needs_adjust = Some(span);
        }
        if meta == Some(MetaKind::Currency)
            && matches!(def.kind, FieldKind::Px | FieldKind::Turnover)
        {
            self.need(DatasetId::EntityMap, span)?;
        }
        let ty = meta.map_or_else(|| value_type_ty(def.value_type), meta_ty);
        let fnode = FieldNode {
            def,
            spec,
            meta,
            fx_to,
            fill,
            mask,
        };
        let mut t = TExpr::new(ty, Node::Field(Box::new(fnode)));
        if let Some(s) = scale {
            if meta.is_none() {
                t = TExpr::new(
                    Ty::F64,
                    Node::Bin(
                        BinOp::Div,
                        Box::new(t),
                        Box::new(TExpr::new(Ty::F64, Node::Lit(Lit::F64(s.divisor())))),
                    ),
                );
            }
        }
        Ok(t)
    }

    fn field_dates(&self, pv: &PValue, span: Span) -> QResult<(Date, Date)> {
        let one = |b: &DBound| -> QResult<Date> {
            let (d, kind) = resolve_bound(b, &self.anchor, span)?;
            if kind == BoundKind::Absolute && d > self.anchor.date {
                return Err(err(
                    ErrorCode::DateAfterAsOf,
                    span,
                    "per-field `dates` bound is after the `as_of` date",
                ));
            }
            Ok(d)
        };
        let (lo, hi) = match pv {
            PValue::Range {
                lo: RBound::Date(a),
                hi: RBound::Date(b),
                ..
            } => (one(a)?, one(b)?),
            PValue::Range { .. } => {
                return Err(err(
                    ErrorCode::InvalidRange,
                    span,
                    "`dates` takes date, timestamp or relative bounds",
                ))
            }
            PValue::Bound { b, .. } => {
                let d = one(b)?;
                (d, d)
            }
            PValue::Expr { e } => match &e.kind {
                ExprKind::Date { v } => {
                    let d = one(&DBound::Date(v.clone()))?;
                    (d, d)
                }
                ExprKind::Dur { n, unit } => {
                    let d = one(&DBound::Rel {
                        n: i64::from(*n),
                        unit: *unit,
                    })?;
                    (d, d)
                }
                _ => {
                    return Err(err(
                        ErrorCode::ParameterTypeMismatch,
                        span,
                        "`dates` takes a range or a single date bound",
                    ))
                }
            },
            PValue::Fill { .. } => {
                return Err(err(
                    ErrorCode::ParameterTypeMismatch,
                    span,
                    "`dates` takes a range or a single date bound",
                ))
            }
        };
        if lo > hi {
            return Err(err(ErrorCode::InvalidRange, span, "range has lo > hi"));
        }
        Ok((lo, hi))
    }

    fn leaf_spec(
        &mut self,
        def: &'static FieldDef,
        positional: &[&Expr],
        named: &BTreeMap<&str, (&PValue, Span)>,
        span: Span,
        cx: &Cx,
    ) -> QResult<LeafSpec> {
        let pos_str = |i: usize| -> QResult<String> {
            match positional.get(i).map(|e| &e.kind) {
                Some(ExprKind::Str { v }) => Ok(v.clone()),
                _ => Err(err(
                    ErrorCode::ParameterTypeMismatch,
                    positional.get(i).map_or(span, |e| e.span),
                    "expected a string literal",
                )),
            }
        };
        let column: &'static str = static_column(def);
        Ok(match def.kind {
            FieldKind::Px => LeafSpec::Px { col: column },
            FieldKind::PxReturn => LeafSpec::PxReturn,
            FieldKind::Turnover => LeafSpec::Turnover,
            FieldKind::CaCash => LeafSpec::CaCash,
            FieldKind::CaSplit => LeafSpec::CaSplit,
            FieldKind::Ref => LeafSpec::Ref { col: column },
            FieldKind::Macro => {
                let series = pos_str(0)?;
                if SeriesId::new(series.clone()).is_err() {
                    return Err(err(
                        ErrorCode::InvalidIdentifier,
                        positional[0].span,
                        "invalid macro series id",
                    ));
                }
                let prelim = match named.get("include_preliminary") {
                    None => false,
                    Some((PValue::Expr { e }, _)) if matches!(e.kind, ExprKind::Bool { .. }) => {
                        matches!(e.kind, ExprKind::Bool { v: true })
                    }
                    Some((_, sp)) => {
                        return Err(err(
                            ErrorCode::ParameterTypeMismatch,
                            *sp,
                            "`include_preliminary` takes true or false",
                        ))
                    }
                };
                LeafSpec::Macro { series, prelim }
            }
            FieldKind::Kpi => {
                let metric = pos_str(0)?;
                if metric.is_empty() {
                    return Err(err(
                        ErrorCode::ParameterTypeMismatch,
                        positional[0].span,
                        "empty KPI metric",
                    ));
                }
                if !self.probe.has_column(DatasetId::ExtractedKpis, "known_at") {
                    return Err(QueryError::not_pit_safe(&def.id, span)
                        .with_hint("extracted KPIs gain point-in-time safety once the store writes a `known_at` column"));
                }
                if self.probe.has(DatasetId::EntityMap) {
                    self.datasets.insert(DatasetId::EntityMap);
                }
                let any_review = match named.get("review") {
                    None => false,
                    Some((pv, sp)) => match str_of(pv) {
                        Some("human_verified") => false,
                        Some("any") => true,
                        _ => {
                            return Err(err(
                                ErrorCode::ParameterTypeMismatch,
                                *sp,
                                "`review` is \"human_verified\" or \"any\"",
                            ))
                        }
                    },
                };
                LeafSpec::Kpi { metric, any_review }
            }
            FieldKind::Fx => {
                let pair = pos_str(0)?;
                let ok = pair.len() == 6
                    && pair.is_char_boundary(3)
                    && CurrencyCode::parse(&pair[..3]).is_ok()
                    && CurrencyCode::parse(&pair[3..]).is_ok();
                if !ok {
                    return Err(err(
                        ErrorCode::InvalidIdentifier,
                        positional[0].span,
                        "FX pair is two ISO codes (`\"USDBRL\"`)",
                    ));
                }
                self.need(DatasetId::EntityMap, span)?;
                LeafSpec::Fx { pair }
            }
            FieldKind::Fund => {
                self.need(DatasetId::EntityMap, span)?;
                self.fund_spec(def, column, named, span, cx)?
            }
            FieldKind::Est => self.est_spec(def, column, named, span, cx)?,
            FieldKind::EstHorizon => {
                let stat = self.stat(named, false)?;
                if let Some((pv, sp)) = named.get("source") {
                    if word_of(pv) != Some("consensus") {
                        return Err(err(
                            ErrorCode::ParameterTypeMismatch,
                            *sp,
                            "`est.target_price` has `source = consensus` only",
                        ));
                    }
                }
                LeafSpec::EstHorizon {
                    metric: column,
                    stat,
                }
            }
            FieldKind::Member | FieldKind::Derived => {
                return Err(err(
                    ErrorCode::CatalogUnavailable,
                    span,
                    "unexpected field kind",
                ))
            }
        })
    }

    fn stat(
        &self,
        named: &BTreeMap<&str, (&PValue, Span)>,
        blended: bool,
    ) -> QResult<&'static str> {
        let s: &'static str = match named.get("stat") {
            None => "mean",
            Some((pv, sp)) => match word_of(pv) {
                Some("mean") => "mean",
                Some("median") => "median",
                Some("high") => "high",
                Some("low") => "low",
                Some("count") => "count",
                Some("std") => "std",
                _ => {
                    return Err(err(
                        ErrorCode::ParameterTypeMismatch,
                        *sp,
                        "`stat` is mean, median, high, low, count or std",
                    ))
                }
            },
        };
        if blended && !matches!(s, "mean" | "median") {
            let sp = named.get("stat").map_or(Span::default(), |x| x.1);
            return Err(err(
                ErrorCode::BlendedStatUnsupported,
                sp,
                "blended periods support `stat = mean` or `median` only",
            ));
        }
        Ok(s)
    }

    fn period_sel(
        &mut self,
        named: &BTreeMap<&str, (&PValue, Span)>,
        forward: bool,
        period_q: Option<bool>,
        default: PeriodSel,
        cx: &Cx,
        field_span: Span,
    ) -> QResult<PeriodSel> {
        let off = named.get("offset");
        let fis = named.get("fiscal");
        if let (Some(_), Some((_, sp))) = (off, fis) {
            return Err(err(
                ErrorCode::ConflictingPeriodParams,
                *sp,
                "give either `offset` or `fiscal`, not both",
            ));
        }
        let max_fwd = if period_q == Some(true) { 8 } else { 5 };
        let check_off = |v: i64, sp: Span| -> QResult<()> {
            if v.checked_abs().is_none_or(|a| a > MAX_OFFSET) {
                return Err(err(
                    ErrorCode::InvalidInteger,
                    sp,
                    "`offset` is limited to -400..400",
                ));
            }
            if forward {
                if v <= 0 {
                    return Err(err(
                        ErrorCode::ParameterTypeMismatch,
                        sp,
                        "estimate offsets are forward indexes starting at 1",
                    ));
                }
                if v > max_fwd {
                    return Err(err(
                        ErrorCode::ParameterTypeMismatch,
                        sp,
                        "estimate offsets are limited to 1..5 (FY) or 1..8 (FQ)",
                    ));
                }
            } else if v > 0 {
                return Err(err(
                    ErrorCode::ForwardOffsetOnActuals,
                    sp,
                    "actuals cannot look forward: `offset` must be <= 0",
                )
                .with_hint("use `est.*` fields for forward periods"));
            }
            Ok(())
        };
        let sel = if let Some((pv, sp)) = off {
            match pv {
                PValue::Expr { e } => match e.kind {
                    ExprKind::Int { v } => {
                        check_off(v, *sp)?;
                        PeriodSel::Offset(v)
                    }
                    _ => {
                        return Err(err(
                            ErrorCode::ParameterTypeMismatch,
                            *sp,
                            "`offset` takes an integer or an integer range",
                        ))
                    }
                },
                PValue::Range {
                    lo: RBound::Int(a),
                    hi: RBound::Int(b),
                    ..
                } => {
                    if a > b {
                        return Err(err(ErrorCode::InvalidRange, *sp, "range has lo > hi"));
                    }
                    check_off(*a, *sp)?;
                    check_off(*b, *sp)?;
                    if b - a + 1 > MAX_PERIODS {
                        return Err(err(
                            ErrorCode::InvalidInteger,
                            *sp,
                            "`offset` ranges are limited to 40 periods",
                        ));
                    }
                    PeriodSel::OffsetRange(*a, *b)
                }
                _ => {
                    return Err(err(
                        ErrorCode::InvalidRange,
                        *sp,
                        "`offset` ranges take integer bounds",
                    ))
                }
            }
        } else if let Some((pv, sp)) = fis {
            let label = |q: Option<u8>, sp: Span| -> QResult<()> {
                match (period_q, q) {
                    (Some(true), Some(_)) | (Some(false), None) => Ok(()),
                    (Some(true), None) => Err(err(
                        ErrorCode::ParameterTypeMismatch,
                        sp,
                        "`FYyyyy` labels need `period = FY`",
                    )),
                    (Some(false), Some(_)) => Err(err(
                        ErrorCode::ParameterTypeMismatch,
                        sp,
                        "quarter labels need `period = FQ`",
                    )),
                    (None, _) => Err(err(
                        ErrorCode::ParameterTypeMismatch,
                        sp,
                        "`fiscal` needs `period = FY` or `period = FQ`",
                    )),
                }
            };
            match pv {
                PValue::Expr { e } => match e.kind {
                    ExprKind::Fiscal { year, quarter } => {
                        label(quarter, *sp)?;
                        PeriodSel::Fiscal(year, quarter)
                    }
                    _ => {
                        return Err(err(
                            ErrorCode::ParameterTypeMismatch,
                            *sp,
                            "`fiscal` takes `FYyyyy`, `yyyyQn` or a range",
                        ))
                    }
                },
                PValue::Range {
                    lo:
                        RBound::Fiscal {
                            year: y1,
                            quarter: q1,
                        },
                    hi:
                        RBound::Fiscal {
                            year: y2,
                            quarter: q2,
                        },
                    ..
                } => {
                    if q1.is_some() != q2.is_some() {
                        return Err(err(
                            ErrorCode::InvalidRange,
                            *sp,
                            "fiscal range mixes FY and quarter labels",
                        ));
                    }
                    label(*q1, *sp)?;
                    let (a, b) = ((*y1, *q1), (*y2, *q2));
                    if fiscal_ordinal(a) > fiscal_ordinal(b) {
                        return Err(err(ErrorCode::InvalidRange, *sp, "range has lo > hi"));
                    }
                    if fiscal_ordinal(b) - fiscal_ordinal(a) + 1 > MAX_PERIODS {
                        return Err(QueryError::too_large(
                            "period ranges are limited to 40 periods",
                            *sp,
                        ));
                    }
                    PeriodSel::FiscalRange(a, b)
                }
                _ => {
                    return Err(err(
                        ErrorCode::InvalidRange,
                        *sp,
                        "`fiscal` ranges take fiscal labels",
                    ))
                }
            }
        } else {
            default
        };
        if sel.is_multi() {
            if cx.in_fn_arg || cx.in_window || cx.in_of {
                return Err(err(
                    ErrorCode::MultiPeriodNotAllowedHere,
                    field_span,
                    "a period range is not allowed inside a function argument",
                ));
            }
            if cx.in_screen || cx.grouped {
                return Err(err(
                    ErrorCode::MultiPeriodNotAllowedHere,
                    field_span,
                    "period ranges are not allowed in `screen(...)`, `where` or grouped queries",
                ));
            }
            self.item_multi = true;
        }
        Ok(sel)
    }

    fn register_multi(&mut self, sel: PeriodSel, key: String, span: Span) -> QResult<()> {
        if !sel.is_multi() {
            return Ok(());
        }
        match &self.multi {
            Some((s, k, _)) if *s != sel || *k != key => Err(err(
                ErrorCode::IncompatiblePeriodSets,
                span,
                "all multi-period items of one query must use the same period spec",
            )),
            Some(_) => Ok(()),
            None => {
                self.multi = Some((sel, key, span));
                Ok(())
            }
        }
    }

    fn fund_spec(
        &mut self,
        def: &'static FieldDef,
        metric: &'static str,
        named: &BTreeMap<&str, (&PValue, Span)>,
        span: Span,
        cx: &Cx,
    ) -> QResult<LeafSpec> {
        let period = match named.get("period") {
            None => FaPeriod::LTM,
            Some((pv, sp)) => match word_of(pv) {
                Some("FY") => FaPeriod::FY,
                Some("FQ") => FaPeriod::FQ,
                Some("LTM") => FaPeriod::LTM,
                Some("NTM" | "BF1" | "BF2") => {
                    return Err(err(
                        ErrorCode::PeriodRequiresEstimates,
                        *sp,
                        "forward/blended periods need an `est.*` field",
                    )
                    .with_hint("actuals take `period = FY | FQ | LTM`"))
                }
                _ => {
                    return Err(err(
                        ErrorCode::ParameterTypeMismatch,
                        *sp,
                        "`period` is FY, FQ or LTM",
                    ))
                }
            },
        };
        let year_end = match named.get("year_end") {
            None => None,
            Some((pv, sp)) => match str_of(pv) {
                Some("fiscal") => None,
                Some(s) => {
                    let parsed = s
                        .split_once('-')
                        .and_then(|(m, d)| Some((m.parse::<i8>().ok()?, d.parse::<i8>().ok()?)))
                        .filter(|(m, d)| {
                            s.len() == 5 && jiff::civil::Date::new(2023, *m, *d).is_ok()
                        });
                    let Some(md) = parsed else {
                        return Err(err(
                            ErrorCode::ParameterTypeMismatch,
                            *sp,
                            "`year_end` is \"fiscal\" or \"MM-DD\" (not 02-29)",
                        ));
                    };
                    if period != FaPeriod::FY {
                        return Err(err(
                            ErrorCode::ParameterTypeMismatch,
                            *sp,
                            "calendarisation (`year_end`) needs `period = FY`",
                        ));
                    }
                    Some(md)
                }
                None => {
                    return Err(err(
                        ErrorCode::ParameterTypeMismatch,
                        *sp,
                        "`year_end` takes a string",
                    ))
                }
            },
        };
        let period_q = match period {
            FaPeriod::FY => Some(false),
            FaPeriod::FQ => Some(true),
            FaPeriod::LTM => None,
        };
        let sel = self.period_sel(named, false, period_q, PeriodSel::Offset(0), cx, span)?;
        self.register_multi(sel, format!("fa|{period:?}|{year_end:?}"), span)?;
        Ok(LeafSpec::Fund {
            metric,
            flow: def.flow,
            period,
            sel,
            year_end,
        })
    }

    fn est_spec(
        &mut self,
        def: &'static FieldDef,
        metric: &'static str,
        named: &BTreeMap<&str, (&PValue, Span)>,
        span: Span,
        cx: &Cx,
    ) -> QResult<LeafSpec> {
        let _ = def;
        let period = match named.get("period") {
            None => EstPeriod::FY,
            Some((pv, sp)) => match word_of(pv) {
                Some("FY") => EstPeriod::FY,
                Some("FQ") => EstPeriod::FQ,
                Some("BF1" | "NTM") => EstPeriod::Blend(1),
                Some("BF2") => EstPeriod::Blend(2),
                _ => {
                    return Err(err(
                        ErrorCode::ParameterTypeMismatch,
                        *sp,
                        "`period` is FY, FQ, NTM, BF1 or BF2",
                    ))
                }
            },
        };
        let blended = matches!(period, EstPeriod::Blend(_));
        let stat = self.stat(named, blended)?;
        let source: &'static str = match named.get("source") {
            None => "consensus",
            Some((pv, sp)) => match word_of(pv) {
                Some("consensus") => "consensus",
                Some("guidance") => "guidance",
                _ => {
                    return Err(err(
                        ErrorCode::ParameterTypeMismatch,
                        *sp,
                        "`source` is consensus or guidance",
                    ))
                }
            },
        };
        if blended {
            if let Some((_, sp)) = named.get("offset").or_else(|| named.get("fiscal")) {
                return Err(err(
                    ErrorCode::ParameterTypeMismatch,
                    *sp,
                    "blended periods take no `offset` or `fiscal`",
                ));
            }
        }
        let period_q = match period {
            EstPeriod::FY => Some(false),
            EstPeriod::FQ => Some(true),
            EstPeriod::Blend(_) => None,
        };
        let sel = self.period_sel(named, true, period_q, PeriodSel::Offset(1), cx, span)?;
        self.register_multi(sel, format!("est|{period:?}|{stat}|{source}"), span)?;
        if self.probe.has(DatasetId::EntityMap) {
            self.datasets.insert(DatasetId::EntityMap);
        }
        if self.probe.has(DatasetId::FundamentalsPit) {
            self.datasets.insert(DatasetId::FundamentalsPit);
        }
        Ok(LeafSpec::Est {
            metric,
            stat,
            source,
            period,
            sel,
        })
    }
}

/// `p0 AND p1 AND …` as a balanced tree (left part first; for up to three predicates this
/// is the left-deep chain `(p0 AND p1) AND p2`).
fn and_balanced(mut preds: Vec<TExpr>) -> Option<TExpr> {
    match preds.len() {
        0 => None,
        1 => preds.pop(),
        n => {
            let right = preds.split_off(n - n / 2);
            let l = and_balanced(preds)?;
            let r = and_balanced(right)?;
            Some(TExpr::new(
                Ty::Bool,
                Node::Bin(BinOp::And, Box::new(l), Box::new(r)),
            ))
        }
    }
}

fn lit_ty(l: &Lit) -> Ty {
    match l {
        Lit::I64(_) => Ty::I64,
        Lit::F64(_) => Ty::F64,
        Lit::Utf8(_) => Ty::Utf8,
        Lit::Bool(_) => Ty::Bool,
        Lit::Date(_) => Ty::Date,
        Lit::Ts(_) => Ty::Ts,
        Lit::Null => Ty::Null,
    }
}

fn static_column(def: &'static FieldDef) -> &'static str {
    def.column.as_deref().unwrap_or("value")
}

fn static_unit(u: &str) -> &'static str {
    match u {
        "price" => "price",
        "shares" => "shares",
        "currency" => "currency",
        "currency_per_share" => "currency_per_share",
        "ratio" => "ratio",
        "pct" => "pct",
        "text" => "text",
        "count" => "count",
        _ => "value",
    }
}

/// The field definition when the item is a bare field reference (name or field call).
fn bare_field(e: &Expr) -> Option<&'static FieldDef> {
    match &e.kind {
        ExprKind::Name { v } => catalog::field(v),
        ExprKind::Call { name, .. } => catalog::field(name),
        _ => None,
    }
}

fn per_field_scale(e: &Expr) -> Option<Scale> {
    let ExprKind::Call { name, args } = &e.kind else {
        return None;
    };
    catalog::field(name)?;
    args.iter().find_map(|a| match a {
        Arg::Named { name, v, .. } if name == "scale" => word_of(v).and_then(Scale::parse),
        _ => None,
    })
}

fn bind_args<'e>(
    fdef: &FunctionDef,
    args: &'e [Arg],
    span: Span,
    series: bool,
) -> QResult<Vec<Option<Bound<'e>>>> {
    let variadic = fdef.params.last().is_some_and(|p| p.name.ends_with("..."));
    let fixed = if variadic {
        fdef.params.len() - 1
    } else {
        fdef.params.len()
    };
    let mut out: Vec<Option<Bound<'e>>> = (0..fdef.params.len()).map(|_| None).collect();
    let mut pi = 0usize;
    for a in args {
        match a {
            Arg::Pos { e } => {
                if pi < fixed {
                    out[pi] = Some(Bound::E(e));
                    pi += 1;
                } else if variadic {
                    out.push(Some(Bound::E(e)));
                } else {
                    if series && matches!(e.kind, ExprKind::Dur { .. } | ExprKind::AllWindow) {
                        return Err(err(
                            ErrorCode::InvalidWindow,
                            e.span,
                            format!("`{}` takes no window", fdef.name),
                        )
                        .with_hint(
                            "cumulative and step functions run over evaluation steps, not a window",
                        ));
                    }
                    return Err(err(
                        ErrorCode::ArityMismatch,
                        e.span,
                        format!("too many arguments for `{}`", fdef.name),
                    ));
                }
            }
            Arg::Named { name, v, span: psp } => {
                let Some(i) = fdef
                    .params
                    .iter()
                    .position(|p| p.name == name && !p.name.ends_with("..."))
                else {
                    return Err(err(
                        ErrorCode::UnknownParameter,
                        *psp,
                        format!("`{}` has no parameter `{name}`", fdef.name),
                    ));
                };
                if out[i].is_some() {
                    return Err(err(
                        ErrorCode::DuplicateParameter,
                        *psp,
                        format!("parameter `{name}` given twice"),
                    ));
                }
                out[i] = Some(Bound::P(v));
            }
        }
    }
    for (i, p) in fdef.params.iter().enumerate() {
        if p.required && out.get(i).is_none_or(Option::is_none) && !p.name.ends_with("...") {
            return Err(err(
                ErrorCode::ArityMismatch,
                span,
                format!("`{}` needs `{}`", fdef.name, p.name),
            ));
        }
    }
    Ok(out)
}

fn int_of(b: &Bound<'_>) -> Option<i64> {
    match b.expr()?.kind {
        ExprKind::Int { v } => Some(v),
        _ => None,
    }
}

fn int_arg(b: &[Option<Bound<'_>>], i: usize, span: Span, lo: i64, hi: i64) -> QResult<i64> {
    opt_int_arg(b, i, span, lo, hi)?
        .ok_or_else(|| err(ErrorCode::ArityMismatch, span, "missing integer argument"))
}

fn opt_int_arg(
    b: &[Option<Bound<'_>>],
    i: usize,
    span: Span,
    lo: i64,
    hi: i64,
) -> QResult<Option<i64>> {
    let Some(bv) = b.get(i).and_then(Option::as_ref) else {
        return Ok(None);
    };
    if let Some(e) = bv.expr() {
        if matches!(e.kind, ExprKind::Dur { .. } | ExprKind::AllWindow) {
            return Err(err(
                ErrorCode::InvalidWindow,
                e.span,
                "this argument counts evaluation steps; it is not a window",
            ));
        }
    }
    let v = int_of(bv).ok_or_else(|| {
        err(
            ErrorCode::ParameterTypeMismatch,
            bv.span(),
            "expected an integer literal",
        )
    })?;
    if v < lo || v > hi {
        return Err(err(
            ErrorCode::InvalidInteger,
            bv.span(),
            format!("integer out of range {lo}..{hi}"),
        ));
    }
    let _ = span;
    Ok(Some(v))
}

fn f64_arg(
    b: &[Option<Bound<'_>>],
    i: usize,
    span: Span,
    lo: f64,
    hi: f64,
    inclusive: bool,
) -> QResult<f64> {
    let Some(bv) = b.get(i).and_then(Option::as_ref) else {
        return Err(err(
            ErrorCode::ArityMismatch,
            span,
            "missing numeric argument",
        ));
    };
    let v = match bv.expr().map(|e| &e.kind) {
        Some(ExprKind::Num { v }) => *v,
        Some(ExprKind::Int { v }) => *v as f64,
        _ => {
            return Err(err(
                ErrorCode::ParameterTypeMismatch,
                bv.span(),
                "expected a numeric literal",
            ))
        }
    };
    let ok = if inclusive {
        v >= lo && v <= hi
    } else {
        v > lo && v < hi
    };
    if !ok {
        return Err(err(
            ErrorCode::ParameterTypeMismatch,
            bv.span(),
            "numeric argument out of range",
        ));
    }
    Ok(v)
}

/// Whether a field id is in the catalog with `PeriodModel::Estimate`.
#[must_use]
pub fn is_estimate_field(id: &str) -> bool {
    catalog::field(id).is_some_and(|f| f.period_model == PeriodModel::Estimate)
}
