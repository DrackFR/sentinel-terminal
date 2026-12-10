//! Typed, resolved IR produced by the type checker and consumed by the planner.
//!
//! Separate from the AST: names are resolved (fields, functions, `let` bindings inlined,
//! aliases canonicalised), relative dates are resolved against `as_of`, and every node
//! carries its value type.

use std::collections::BTreeSet;

use jiff::civil::Date;
use sha2::{Digest, Sha256};

use super::ast::{Adjust, BinOp, Freq, MetaKind, Pit, SetOp, Shape};
use super::dates::Anchor;
use super::lexer::DUnit;
use crate::catalog::{DatasetId, FieldDef};

/// Value types.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Ty {
    F64,
    I64,
    Bool,
    Utf8,
    Date,
    /// Timestamp (ns UTC); stored as BIGINT ns inside the SQL.
    Ts,
    /// Untyped `null` literal.
    Null,
}

impl Ty {
    /// Numeric (F64 or I64).
    #[must_use]
    pub fn is_num(self) -> bool {
        matches!(self, Ty::F64 | Ty::I64)
    }

    /// Name for messages.
    #[must_use]
    pub fn name(self) -> &'static str {
        match self {
            Ty::F64 => "f64",
            Ty::I64 => "i64",
            Ty::Bool => "bool",
            Ty::Utf8 => "utf8",
            Ty::Date => "date",
            Ty::Ts => "timestamp",
            Ty::Null => "null",
        }
    }

    /// Whether two types may be compared / unified.
    #[must_use]
    pub fn compatible(self, other: Ty) -> bool {
        self == other || self == Ty::Null || other == Ty::Null || (self.is_num() && other.is_num())
    }
}

/// Literal values (always bound as parameters).
#[derive(Debug, Clone, PartialEq)]
pub enum Lit {
    I64(i64),
    F64(f64),
    Utf8(String),
    Bool(bool),
    Date(Date),
    /// ns since epoch.
    Ts(i64),
    Null,
}

/// Fundamentals period kind.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum FaPeriod {
    FY,
    FQ,
    LTM,
}

/// Estimates period kind.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum EstPeriod {
    FY,
    FQ,
    /// Blended forward `BFn` (n = 1 or 2).
    Blend(u8),
}

/// Which period a fiscal leaf selects.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum PeriodSel {
    /// Relative offset (actuals: ≤ 0, estimates: ≥ 1).
    Offset(i64),
    /// Absolute fiscal label (`quarter` None = FY).
    Fiscal(i32, Option<u8>),
    /// Offset range — value chosen by the root frame's period slot.
    OffsetRange(i64, i64),
    /// Fiscal label range — label chosen by the period slot.
    FiscalRange((i32, Option<u8>), (i32, Option<u8>)),
}

impl PeriodSel {
    /// Multi-period selection.
    #[must_use]
    pub fn is_multi(self) -> bool {
        matches!(
            self,
            PeriodSel::OffsetRange(..) | PeriodSel::FiscalRange(..)
        )
    }

    /// Number of periods selected.
    #[must_use]
    pub fn count(self) -> i64 {
        match self {
            PeriodSel::Offset(_) | PeriodSel::Fiscal(..) => 1,
            PeriodSel::OffsetRange(lo, hi) => hi - lo + 1,
            PeriodSel::FiscalRange(lo, hi) => fiscal_ordinal(hi) - fiscal_ordinal(lo) + 1,
        }
    }
}

/// Ordinal of a fiscal label (FY: year; quarter: year*4 + q - 1).
#[must_use]
pub fn fiscal_ordinal(l: (i32, Option<u8>)) -> i64 {
    match l {
        (y, None) => i64::from(y),
        (y, Some(q)) => i64::from(y) * 4 + i64::from(q) - 1,
    }
}

/// Leaf implementation details resolved from the catalog and field parameters.
#[derive(Debug, Clone, PartialEq)]
pub enum LeafSpec {
    /// OHLCV column (`open`/`high`/`low`/`close`/`volume`).
    Px { col: &'static str },
    /// Close-to-close return.
    PxReturn,
    /// Raw close × raw volume.
    Turnover,
    /// Dividend/JCP cash per share.
    CaCash,
    /// Share-ratio events.
    CaSplit,
    /// Macro series.
    Macro { series: String, prelim: bool },
    /// Fundamentals.
    Fund {
        metric: &'static str,
        flow: bool,
        period: FaPeriod,
        sel: PeriodSel,
        /// Calendarisation year end (month, day).
        year_end: Option<(i8, i8)>,
    },
    /// Estimates (period metrics).
    Est {
        metric: &'static str,
        stat: &'static str,
        source: &'static str,
        period: EstPeriod,
        sel: PeriodSel,
    },
    /// Estimates (horizon metrics).
    EstHorizon {
        metric: &'static str,
        stat: &'static str,
    },
    /// Entity reference attribute.
    Ref { col: &'static str },
    /// FX close of a pair.
    Fx { pair: String },
    /// Extracted KPI.
    Kpi { metric: String, any_review: bool },
}

/// A resolved field reference with its per-field parameters.
#[derive(Debug, Clone, PartialEq)]
pub struct FieldNode {
    /// Catalog entry.
    pub def: &'static FieldDef,
    /// Leaf spec.
    pub spec: LeafSpec,
    /// Which column the expression yields (`None` = value).
    pub meta: Option<MetaKind>,
    /// Convert monetary values to this currency at the value's date.
    pub fx_to: Option<String>,
    /// Carry forward up to n steps.
    pub fill: Option<u32>,
    /// Inside a `ts.*` window: observations outside `[lo, hi]` are masked.
    pub mask: Option<(Date, Date)>,
}

impl FieldNode {
    /// Leaf identity (spec + conversion + mask), ignoring the selected column and fill.
    #[must_use]
    pub fn leaf_key(&self) -> String {
        format!(
            "{}|{:?}|{:?}|{:?}",
            self.def.id, self.spec, self.fx_to, self.mask
        )
    }
}

/// Window of a `ts.*` reducer.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Window {
    /// Calendar window `(d - n unit, d]`.
    Span(i64, DUnit),
    /// Last `n` weekdays.
    Weekdays(i64),
    /// Expanding from the earliest scanned date.
    All,
}

/// Window reducers.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum TsOp {
    Avg,
    Sum,
    Min,
    Max,
    Median,
    Std,
    Var,
    Skew,
    Kurt,
    Quantile(f64),
    First,
    Last,
    Count,
    Product,
    Cagr,
    Corr,
    Cov,
    Beta,
    Alpha,
    Rsq,
}

/// Expanding (cumulative) reducers.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum CumOp {
    Sum,
    Prod,
    Max,
    Min,
    /// Π(1 + x) − 1.
    Ret,
    /// EWM with decay `1 − α`.
    Ewm(f64),
}

/// Cross-sectional operators.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum XsOp {
    Rank,
    PctRank,
    Zscore,
    Demean,
    Winsorize(f64),
    Bucket(i64),
    Neutralize,
    Top(i64),
    Bottom(i64),
    Avg,
    Sum,
    Median,
    Min,
    Max,
    Std,
    Var,
    Skew,
    Kurt,
    Count,
    Quantile(f64),
    Wavg,
    Corr,
    Cov,
}

impl XsOp {
    /// Aggregates broadcast (ungrouped) or collapse (grouped).
    #[must_use]
    pub fn is_aggregate(self) -> bool {
        !matches!(
            self,
            XsOp::Rank
                | XsOp::PctRank
                | XsOp::Zscore
                | XsOp::Demean
                | XsOp::Winsorize(_)
                | XsOp::Bucket(_)
                | XsOp::Neutralize
                | XsOp::Top(_)
                | XsOp::Bottom(_)
        )
    }
}

/// Scalar (element-wise) functions.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ScalarFn {
    Abs,
    Sign,
    Sqrt,
    Exp,
    Ln,
    Log10,
    Ceil,
    Floor,
    Round,
    Mod,
    Pow,
    Clip,
    Least,
    Greatest,
    Coalesce,
    IfElse,
    IsNull,
    Lower,
    Upper,
    Len,
    Contains,
    StartsWith,
    EndsWith,
    Concat,
    Year,
    Quarter,
    Month,
    Day,
    Weekday,
    DaysBetween,
}

/// Typed expression.
///
/// `h` is a structural identity (128 bits of SHA-256 over the type, the node's own data
/// and the children's identities), computed once in [`TExpr::new`]. The planner keys its
/// caches and its per-frame evaluation memo on it, so equal subtrees are planned once and
/// no key is ever proportional to a subtree's size.
#[derive(Debug, Clone, PartialEq)]
pub struct TExpr {
    /// Value type.
    pub ty: Ty,
    /// Node.
    pub node: Node,
    /// Structural identity (see the type docs).
    pub h: u128,
}

/// `ts.diff` (`x - lag(x, n)`) or `ts.pct_change` / `ts.ret` (`x / lag(x, n) - 1`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum DeltaKind {
    /// Difference.
    Diff,
    /// Relative change.
    Ratio,
}

/// IR nodes.
#[derive(Debug, Clone, PartialEq)]
pub enum Node {
    Lit(Lit),
    Field(Box<FieldNode>),
    /// `member.<col>` of the carrying universe.
    Member(&'static str),
    Neg(Box<TExpr>),
    Not(Box<TExpr>),
    Bin(BinOp, Box<TExpr>, Box<TExpr>),
    /// `date ± n unit`.
    DateShift(Box<TExpr>, i64, DUnit),
    In(Box<TExpr>, Vec<Lit>, bool),
    Between(Box<TExpr>, Box<TExpr>, Box<TExpr>, bool),
    Call(ScalarFn, Vec<TExpr>),
    TsWin {
        op: TsOp,
        args: Vec<TExpr>,
        win: Window,
        min_obs: i64,
    },
    Cum {
        op: CumOp,
        arg: Box<TExpr>,
    },
    /// Value `n` steps earlier; `own_cut` = as known at that step's own cut-off.
    Lag {
        arg: Box<TExpr>,
        n: i64,
        own_cut: bool,
    },
    /// `x` combined with its own lag; `x` is held once (never cloned per use), so nested
    /// `ts.diff`/`ts.pct_change`/`ts.ret` stay linear in size.
    Delta {
        kind: DeltaKind,
        arg: Box<TExpr>,
        n: i64,
        own_cut: bool,
    },
    Xs {
        op: XsOp,
        args: Vec<TExpr>,
        by: Vec<TExpr>,
    },
    Of {
        figi: String,
        arg: Box<TExpr>,
    },
    EvalDate,
    /// Generic carry-forward (derived fields, query-level fill).
    Fill {
        arg: Box<TExpr>,
        steps: u32,
    },
    /// Reference to select item `i` (only in `order`).
    ItemRef(usize),
    /// Reference to group key `i` (grouped `select`/`order`).
    KeyRef(usize),
}

impl TExpr {
    /// Builds a node (computing its structural identity from its children's).
    #[must_use]
    pub fn new(ty: Ty, node: Node) -> Self {
        let h = structural_hash(ty, &node);
        Self { ty, node, h }
    }

    /// Direct children, in evaluation order.
    #[must_use]
    pub fn children(&self) -> Vec<&TExpr> {
        node_children(&self.node)
    }

    /// Visits every sub-expression (pre-order).
    pub fn walk<'a>(&'a self, f: &mut dyn FnMut(&'a TExpr)) {
        f(self);
        match &self.node {
            Node::Lit(_)
            | Node::Field(_)
            | Node::Member(_)
            | Node::EvalDate
            | Node::ItemRef(_)
            | Node::KeyRef(_) => {}
            Node::Neg(e) | Node::Not(e) | Node::DateShift(e, ..) | Node::In(e, ..) => e.walk(f),
            Node::Bin(_, a, b) => {
                a.walk(f);
                b.walk(f);
            }
            Node::Between(a, b, c, _) => {
                a.walk(f);
                b.walk(f);
                c.walk(f);
            }
            Node::Call(_, args) | Node::TsWin { args, .. } => args.iter().for_each(|a| a.walk(f)),
            Node::Xs { args, by, .. } => {
                args.iter().for_each(|a| a.walk(f));
                by.iter().for_each(|a| a.walk(f));
            }
            Node::Cum { arg, .. }
            | Node::Lag { arg, .. }
            | Node::Delta { arg, .. }
            | Node::Of { arg, .. }
            | Node::Fill { arg, .. } => arg.walk(f),
        }
    }

    /// Visits every sub-expression mutably (pre-order). Test-only use: the structural
    /// identity `h` is not recomputed, so a mutated tree must not be planned.
    pub fn walk_mut(&mut self, f: &mut dyn FnMut(&mut TExpr)) {
        f(self);
        match &mut self.node {
            Node::Lit(_)
            | Node::Field(_)
            | Node::Member(_)
            | Node::EvalDate
            | Node::ItemRef(_)
            | Node::KeyRef(_) => {}
            Node::Neg(e) | Node::Not(e) | Node::DateShift(e, ..) | Node::In(e, ..) => e.walk_mut(f),
            Node::Bin(_, a, b) => {
                a.walk_mut(f);
                b.walk_mut(f);
            }
            Node::Between(a, b, c, _) => {
                a.walk_mut(f);
                b.walk_mut(f);
                c.walk_mut(f);
            }
            Node::Call(_, args) | Node::TsWin { args, .. } => {
                args.iter_mut().for_each(|a| a.walk_mut(f))
            }
            Node::Xs { args, by, .. } => {
                args.iter_mut().for_each(|a| a.walk_mut(f));
                by.iter_mut().for_each(|a| a.walk_mut(f));
            }
            Node::Cum { arg, .. }
            | Node::Lag { arg, .. }
            | Node::Delta { arg, .. }
            | Node::Of { arg, .. }
            | Node::Fill { arg, .. } => {
                arg.walk_mut(f);
            }
        }
    }

    /// Whether the expression contains a node matching `pred`.
    pub fn any(&self, pred: &dyn Fn(&TExpr) -> bool) -> bool {
        let mut found = false;
        self.walk(&mut |e| {
            if pred(e) {
                found = true;
            }
        });
        found
    }

    /// Number of nodes.
    #[must_use]
    pub fn size(&self) -> usize {
        let mut n = 0usize;
        self.walk(&mut |_| n += 1);
        n
    }
}

/// Universe-carried attributes available to `member.*`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Carrier {
    /// `holdings("ODI:..")`.
    Holdings,
    /// `holdings("PORT:..")` / `portfolio`.
    Portfolio,
    /// `peers(.., scheme = "curated:..")`.
    CuratedPeers,
}

impl Carrier {
    /// Whether this carrier exposes `member.<col>`.
    #[must_use]
    pub fn has(self, col: &str) -> bool {
        match self {
            Carrier::Holdings => matches!(col, "weight" | "quantity" | "market_value"),
            Carrier::Portfolio => matches!(col, "weight" | "quantity"),
            Carrier::CuratedPeers => col == "rank",
        }
    }
}

/// Typed universe.
#[derive(Debug, Clone, PartialEq)]
pub enum TUniverse {
    Ids {
        figis: Vec<String>,
        leis: Vec<String>,
        odis: Vec<String>,
    },
    Members {
        index: String,
    },
    Watchlist {
        name: String,
    },
    Screen {
        base: Box<TUniverse>,
        pred: TExpr,
    },
    HoldingsOdi {
        holder: String,
        at: Option<Date>,
    },
    Portfolio {
        name: String,
        at: Option<Date>,
    },
    PeersSector {
        anchor: String,
    },
    PeersCurated {
        anchor: String,
        scheme: String,
    },
    All {
        kwargs: Vec<(&'static str, Vec<String>)>,
    },
    Listing {
        base: Box<TUniverse>,
        mic: String,
    },
    Primary {
        base: Box<TUniverse>,
    },
    Set {
        op: SetOp,
        l: Box<TUniverse>,
        r: Box<TUniverse>,
    },
}

impl TUniverse {
    /// Carrier of `member.*` attributes, if this universe is a single carrying term
    /// optionally wrapped in `screen(...)`.
    #[must_use]
    pub fn carrier(&self) -> Option<Carrier> {
        match self {
            TUniverse::HoldingsOdi { .. } => Some(Carrier::Holdings),
            TUniverse::Portfolio { .. } => Some(Carrier::Portfolio),
            TUniverse::PeersCurated { .. } => Some(Carrier::CuratedPeers),
            TUniverse::Screen { base, .. } => base.carrier(),
            _ => None,
        }
    }

    /// Explicit FIGIs when the universe is built only from FIGI literals (for pushdown).
    #[must_use]
    pub fn explicit_figis(&self) -> Option<BTreeSet<String>> {
        match self {
            TUniverse::Ids { figis, leis, odis } if leis.is_empty() && odis.is_empty() => {
                Some(figis.iter().cloned().collect())
            }
            TUniverse::Screen { base, .. } => base.explicit_figis(),
            TUniverse::Set { op, l, r } => {
                let (a, b) = (l.explicit_figis(), r.explicit_figis());
                match op {
                    SetOp::Union => Some(a?.union(&b?).cloned().collect()),
                    SetOp::Intersect => match (a, b) {
                        (Some(a), Some(b)) => Some(a.intersection(&b).cloned().collect()),
                        (Some(a), None) | (None, Some(a)) => Some(a),
                        (None, None) => None,
                    },
                    SetOp::Difference => a,
                }
            }
            _ => None,
        }
    }

    /// Compile-time size estimate per date (for the 50M-cell limit).
    #[must_use]
    pub fn estimate(&self) -> u64 {
        match self {
            TUniverse::Ids { figis, leis, odis } => {
                (figis.len() + 4 * (leis.len() + odis.len())) as u64
            }
            TUniverse::Members { .. }
            | TUniverse::Watchlist { .. }
            | TUniverse::HoldingsOdi { .. }
            | TUniverse::Portfolio { .. } => 1_000,
            TUniverse::PeersSector { .. } | TUniverse::PeersCurated { .. } => 200,
            TUniverse::All { .. } => 20_000,
            TUniverse::Screen { base, .. } | TUniverse::Primary { base } => base.estimate(),
            // Upper bounds: computed in u128, clamped to u64::MAX.
            TUniverse::Listing { base, .. } => {
                u64::try_from(u128::from(base.estimate()) * 2).unwrap_or(u64::MAX)
            }
            TUniverse::Set { op, l, r } => match op {
                SetOp::Union => u64::try_from(u128::from(l.estimate()) + u128::from(r.estimate()))
                    .unwrap_or(u64::MAX),
                SetOp::Intersect => l.estimate().min(r.estimate()),
                SetOp::Difference => l.estimate(),
            },
        }
    }
}

/// Calendar spec: weekday calendar of `[lo, hi]` at `freq`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct CalSpec {
    pub lo: Date,
    pub hi: Date,
    pub freq: Freq,
}

/// Presentation scale of an output column.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Scale {
    K,
    M,
    Bn,
    Tn,
}

impl Scale {
    /// Parses `k|m|bn|tn`.
    #[must_use]
    pub fn parse(s: &str) -> Option<Self> {
        Some(match s {
            "k" => Scale::K,
            "m" => Scale::M,
            "bn" => Scale::Bn,
            "tn" => Scale::Tn,
            _ => return None,
        })
    }

    /// Divisor.
    #[must_use]
    pub fn divisor(self) -> f64 {
        match self {
            Scale::K => 1e3,
            Scale::M => 1e6,
            Scale::Bn => 1e9,
            Scale::Tn => 1e12,
        }
    }

    /// Spelling.
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Scale::K => "k",
            Scale::M => "m",
            Scale::Bn => "bn",
            Scale::Tn => "tn",
        }
    }
}

/// An output item (select item or group key).
#[derive(Debug, Clone, PartialEq)]
pub struct TItem {
    /// Output column name.
    pub name: String,
    /// Expression.
    pub expr: TExpr,
    /// Index into [`TQuery::calendars`] (1 = query calendar).
    pub cal: usize,
    /// Presentation scale recorded in Arrow field metadata.
    pub scale: Option<Scale>,
    /// Unit of a bare field item.
    pub unit: Option<&'static str>,
    /// Multi-period item.
    pub multi: bool,
}

/// Multi-period output spec shared by all multi-period items.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MultiSpec {
    /// Period selection (a range).
    pub sel: PeriodSel,
    /// Index of the first multi-period item (supplies the key columns).
    pub item: usize,
}

/// Resolved options.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ROptions {
    pub nulls: &'static str,
    pub sort_id_date: bool,
    pub date_as_timestamp: bool,
    pub scale: Option<Scale>,
    pub addcols_meta: bool,
}

/// The typed query.
#[derive(Debug, Clone)]
pub struct TQuery {
    pub anchor: Anchor,
    pub pit: Pit,
    pub adjust: Option<Adjust>,
    pub universe: TUniverse,
    pub where_pred: Option<TExpr>,
    pub keys: Vec<TItem>,
    pub items: Vec<TItem>,
    pub order: Option<(TExpr, bool)>,
    pub limit: Option<u64>,
    pub shape: Shape,
    pub options: ROptions,
    /// 0 = base weekday calendar (filled by the planner), 1 = query calendar, 2.. = item calendars.
    pub calendars: Vec<CalSpec>,
    /// Lag steps needed before each calendar's first output date.
    pub cal_prefix: Vec<usize>,
    pub multi: Option<MultiSpec>,
    pub datasets: BTreeSet<DatasetId>,
    /// `of(...)` instruments.
    pub lookups: BTreeSet<String>,
    /// Largest window / lookback in calendar days (scan extension).
    pub lookback_days: i64,
    /// Span of the construct with the largest look-back.
    pub lookback_span: super::error::Span,
    /// Span of the stage or item that produced each calendar (parallel to `calendars`).
    pub cal_spans: Vec<super::error::Span>,
    /// Typed nodes built by the type checker.
    pub typed_nodes: usize,
    /// Explain notes (resolved dates, let expansion, alias canonicalisation).
    pub notes: Vec<String>,
}

/// Map of a `MetaKind` to its leaf column alias.
#[must_use]
pub fn meta_col(m: MetaKind) -> &'static str {
    match m {
        MetaKind::Date => "dt",
        MetaKind::KnownAt => "ka",
        MetaKind::PeriodEnd => "pe",
        MetaKind::VintageId => "vi",
        MetaKind::Currency => "cu",
    }
}

/// Direct children of a node, in evaluation order.
fn node_children(node: &Node) -> Vec<&TExpr> {
    match node {
        Node::Lit(_)
        | Node::Field(_)
        | Node::Member(_)
        | Node::EvalDate
        | Node::ItemRef(_)
        | Node::KeyRef(_) => Vec::new(),
        Node::Neg(e) | Node::Not(e) | Node::DateShift(e, ..) | Node::In(e, ..) => vec![e],
        Node::Bin(_, a, b) => vec![a, b],
        Node::Between(a, b, c, _) => vec![a, b, c],
        Node::Call(_, args) | Node::TsWin { args, .. } => args.iter().collect(),
        Node::Xs { args, by, .. } => args.iter().chain(by.iter()).collect(),
        Node::Cum { arg, .. }
        | Node::Lag { arg, .. }
        | Node::Delta { arg, .. }
        | Node::Of { arg, .. }
        | Node::Fill { arg, .. } => vec![arg],
    }
}

/// Structural identity of a node (see [`TExpr`]).
fn structural_hash(ty: Ty, node: &Node) -> u128 {
    let mut d = Sha256::new();
    let own = match node {
        Node::Lit(l) => format!("lit|{l:?}"),
        Node::Field(f) => format!("field|{}|{:?}|{:?}", f.leaf_key(), f.meta, f.fill),
        Node::Member(c) => format!("member|{c}"),
        Node::Neg(_) => "neg".to_owned(),
        Node::Not(_) => "not".to_owned(),
        Node::Bin(op, ..) => format!("bin|{op:?}"),
        Node::DateShift(_, n, u) => format!("shift|{n}|{u:?}"),
        Node::In(_, lits, neg) => format!("in|{neg}|{lits:?}"),
        Node::Between(.., neg) => format!("between|{neg}"),
        Node::Call(f, args) => format!("call|{f:?}|{}", args.len()),
        Node::TsWin {
            op,
            args,
            win,
            min_obs,
        } => format!("tswin|{op:?}|{win:?}|{min_obs}|{}", args.len()),
        Node::Cum { op, .. } => format!("cum|{op:?}"),
        Node::Lag { n, own_cut, .. } => format!("lag|{n}|{own_cut}"),
        Node::Delta {
            kind, n, own_cut, ..
        } => format!("delta|{kind:?}|{n}|{own_cut}"),
        Node::Xs { op, args, by } => format!("xs|{op:?}|{}|{}", args.len(), by.len()),
        Node::Of { figi, .. } => format!("of|{figi}"),
        Node::EvalDate => "evaldate".to_owned(),
        Node::Fill { steps, .. } => format!("fill|{steps}"),
        Node::ItemRef(i) => format!("itemref|{i}"),
        Node::KeyRef(i) => format!("keyref|{i}"),
    };
    d.update(format!("{ty:?}|{own}").as_bytes());
    let children = node_children(node);
    for c in children {
        d.update(b"|");
        d.update(c.h.to_le_bytes());
    }
    let out = d.finalize();
    let mut b = [0u8; 16];
    b.copy_from_slice(&out[..16]);
    u128::from_le_bytes(b)
}
