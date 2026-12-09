//! Canonical SQQ AST (`squant.query.ast.v1`, SPEC-0015 §4.6.1).
//!
//! The text parser and the Python builder both produce this AST. Its serde JSON form is
//! canonical: stages are stored by kind (not textual order), aliases are replaced by their
//! targets, magnitudes are folded, relative dates stay unresolved, and spans are skipped.
//! `query_hash = SHA-256(canonical JSON ‖ CATALOG_VERSION ‖ FUNCTIONS_VERSION)`.

use std::fmt::{self, Write as _};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use super::error::{ErrorCode, QResult, QueryError, Span};
use super::lexer::DUnit;
use crate::catalog::{CATALOG_VERSION, FUNCTIONS_VERSION};

/// AST schema version.
pub const AST_VERSION: &str = "squant.query.ast.v1";

/// A whole query.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct QueryAst {
    /// Always [`AST_VERSION`].
    pub version: String,
    /// `universe` stage.
    pub universe: Option<UExpr>,
    /// `let` bindings in textual order.
    pub lets: Vec<LetBinding>,
    /// `where` predicates (AND-combined), textual order.
    pub wheres: Vec<Expr>,
    /// `select` items (concatenated across stages).
    pub select: Vec<Item>,
    /// `group by` keys.
    pub group_by: Option<Vec<Item>>,
    /// `dates` stage.
    pub dates: Option<DatesStage>,
    /// `as_of` stage.
    pub as_of: Option<AsOfStage>,
    /// `order` stage.
    pub order: Option<OrderStage>,
    /// `limit` stage.
    pub limit: Option<u64>,
    /// `shape` (default `long`).
    pub shape: Shape,
    /// `options` stage (only explicitly given keys are `Some`).
    pub options: Options,
}

impl Default for QueryAst {
    fn default() -> Self {
        Self {
            version: AST_VERSION.to_owned(),
            universe: None,
            lets: Vec::new(),
            wheres: Vec::new(),
            select: Vec::new(),
            group_by: None,
            dates: None,
            as_of: None,
            order: None,
            limit: None,
            shape: Shape::Long,
            options: Options::default(),
        }
    }
}

/// `let IDENT = expr`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LetBinding {
    /// Binding name.
    pub name: String,
    /// Bound expression (inlined at use sites).
    pub expr: Expr,
    /// Span of the name.
    #[serde(skip)]
    pub span: Span,
}

/// `[IDENT =] expr` (select item or group key).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Item {
    /// Output alias.
    pub alias: Option<String>,
    /// Expression.
    pub expr: Expr,
}

/// `dates drange [freq F] [fill f]`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DatesStage {
    /// Inclusive range.
    pub lo: DBound,
    /// Inclusive range end.
    pub hi: DBound,
    /// Calendar frequency (default `D`).
    pub freq: Freq,
    /// Fill rule (default `none`).
    pub fill: Fill,
    /// Span of the range.
    #[serde(skip)]
    pub span: Span,
}

/// `as_of TIMESTAMP [pit ..] [adjust ..] [currency ..]`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AsOfStage {
    /// RFC 3339 instant normalised to UTC (`...Z`).
    pub ts: String,
    /// PIT mode (default `rolling`).
    pub pit: Pit,
    /// Adjustment mode.
    pub adjust: Option<Adjust>,
    /// Output currency for monetary items.
    pub currency: Option<String>,
    /// Span of the stage.
    #[serde(skip)]
    pub span: Span,
}

/// `order expr [asc|desc]`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrderStage {
    /// Ordering expression.
    pub expr: Expr,
    /// Descending.
    pub desc: bool,
}

/// Point-in-time mode.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Pit {
    /// Cut-off `eval_ts(d)` per evaluation date.
    Rolling,
    /// Cut-off `as_of` for every date.
    Fixed,
}

/// Adjustment mode.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Adjust {
    /// Raw traded values.
    Raw,
    /// Share-ratio events only.
    SplitAdjusted,
    /// Share-ratio and cash events.
    TotalReturn,
}

impl Adjust {
    /// SQQ spelling.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Raw => "raw",
            Self::SplitAdjusted => "split_adjusted",
            Self::TotalReturn => "total_return",
        }
    }
}

impl Pit {
    /// SQQ spelling.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Rolling => "rolling",
            Self::Fixed => "fixed",
        }
    }
}

/// Output shape.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Shape {
    /// One row per (date, id[, period]).
    Long,
    /// Pivoted by the executor.
    Wide,
}

/// Calendar frequency.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub enum Freq {
    /// Every weekday.
    D,
    /// Last weekday of each week.
    W,
    /// Last weekday of each month.
    M,
    /// Last weekday of each quarter.
    Q,
    /// Last weekday of each year.
    Y,
}

impl Freq {
    /// Parses an upper-case frequency letter.
    #[must_use]
    pub fn parse(s: &str) -> Option<Self> {
        Some(match s {
            "D" => Self::D,
            "W" => Self::W,
            "M" => Self::M,
            "Q" => Self::Q,
            "Y" => Self::Y,
            _ => return None,
        })
    }

    /// Letter.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::D => "D",
            Self::W => "W",
            Self::M => "M",
            Self::Q => "Q",
            Self::Y => "Y",
        }
    }
}

/// `fill none | prev(n)` (bare `prev` canonicalises to `prev(260)`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Fill {
    /// No fill.
    None,
    /// Carry forward up to `n` evaluation steps.
    Prev(u32),
}

/// Default carry for bare `prev`.
pub const DEFAULT_PREV_STEPS: u32 = 260;

/// Date bound of a range.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DBound {
    /// `YYYY-MM-DD`.
    Date(String),
    /// RFC 3339 instant normalised to UTC.
    Ts(String),
    /// Relative duration, unresolved (`n` signed; `0D` = the `as_of` date).
    Rel {
        /// Signed count.
        n: i64,
        /// Unit.
        unit: DUnit,
    },
}

/// Bound of a parameter range (`dates=`, `fiscal=`, `offset=`).
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RBound {
    /// Date / timestamp / relative bound.
    Date(DBound),
    /// Fiscal label (`quarter` = `None` for `FYyyyy`).
    Fiscal {
        /// Fiscal year.
        year: i32,
        /// Quarter 1..4.
        quarter: Option<u8>,
    },
    /// Signed integer (`offset` ranges).
    Int(i64),
}

/// Options (`options` stage).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Options {
    /// `nulls`.
    pub nulls: Option<String>,
    /// `sort`.
    pub sort: Option<String>,
    /// `date_format`.
    pub date_format: Option<String>,
    /// `scale`.
    pub scale: Option<String>,
    /// `addcols`.
    pub addcols: Option<String>,
}

/// Option keys and their legal values (§4.6.1 `opt`).
pub const OPTION_VALUES: &[(&str, &[&str])] = &[
    ("nulls", &["keep", "drop_empty_rows", "drop_any"]),
    ("sort", &["date_id", "id_date"]),
    ("date_format", &["date", "timestamp"]),
    ("scale", &["none", "k", "m", "bn", "tn"]),
    ("addcols", &["none", "meta"]),
];

impl Options {
    /// Sets a key (`false` if unknown key).
    pub fn set(&mut self, key: &str, value: String) -> bool {
        let slot = match key {
            "nulls" => &mut self.nulls,
            "sort" => &mut self.sort,
            "date_format" => &mut self.date_format,
            "scale" => &mut self.scale,
            "addcols" => &mut self.addcols,
            _ => return false,
        };
        *slot = Some(value);
        true
    }

    /// Whether a key is already set.
    #[must_use]
    pub fn get(&self, key: &str) -> Option<&str> {
        match key {
            "nulls" => self.nulls.as_deref(),
            "sort" => self.sort.as_deref(),
            "date_format" => self.date_format.as_deref(),
            "scale" => self.scale.as_deref(),
            "addcols" => self.addcols.as_deref(),
            _ => None,
        }
    }

    /// No key set.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        OPTION_VALUES.iter().all(|(k, _)| self.get(k).is_none())
    }
}

/// Metadata accessor names (§4.6.1 `META`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MetaKind {
    /// Observation date of the supplying row.
    Date,
    /// `known_at` of the supplying row.
    KnownAt,
    /// Fiscal period end.
    PeriodEnd,
    /// Vintage id.
    VintageId,
    /// Currency.
    Currency,
}

impl MetaKind {
    /// All accessors in canonical order.
    pub const ALL: [MetaKind; 5] = [
        MetaKind::Date,
        MetaKind::KnownAt,
        MetaKind::PeriodEnd,
        MetaKind::VintageId,
        MetaKind::Currency,
    ];

    /// SQQ spelling.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Date => "date",
            Self::KnownAt => "known_at",
            Self::PeriodEnd => "period_end",
            Self::VintageId => "vintage_id",
            Self::Currency => "currency",
        }
    }

    /// Parses an accessor name.
    #[must_use]
    pub fn parse(s: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|m| m.as_str() == s)
    }
}

/// Binary operators.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BinOp {
    Add,
    Sub,
    Mul,
    Div,
    Pow,
    Eq,
    Ne,
    Lt,
    Le,
    Gt,
    Ge,
    And,
    Or,
}

impl BinOp {
    /// SQQ spelling.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Add => "+",
            Self::Sub => "-",
            Self::Mul => "*",
            Self::Div => "/",
            Self::Pow => "^",
            Self::Eq => "==",
            Self::Ne => "!=",
            Self::Lt => "<",
            Self::Le => "<=",
            Self::Gt => ">",
            Self::Ge => ">=",
            Self::And => "and",
            Self::Or => "or",
        }
    }

    /// Binding power (higher binds tighter) for printing.
    const fn prec(self) -> u8 {
        match self {
            Self::Or => 1,
            Self::And => 2,
            Self::Eq | Self::Ne | Self::Lt | Self::Le | Self::Gt | Self::Ge => 4,
            Self::Add | Self::Sub => 5,
            Self::Mul | Self::Div => 6,
            Self::Pow => 8,
        }
    }
}

/// Expression with span (span is not serialised).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Expr {
    /// Node.
    pub kind: ExprKind,
    /// Source span.
    #[serde(skip)]
    pub span: Span,
}

impl Expr {
    /// Builds a node.
    #[must_use]
    pub fn new(kind: ExprKind, span: Span) -> Self {
        Self { kind, span }
    }
}

/// Expression nodes.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "k", rename_all = "snake_case", deny_unknown_fields)]
pub enum ExprKind {
    /// Integer literal.
    Int { v: i64 },
    /// F64 literal (magnitudes folded).
    Num { v: f64 },
    /// String literal.
    Str { v: String },
    /// Boolean literal.
    Bool { v: bool },
    /// `null`.
    Null,
    /// `YYYY-MM-DD`.
    Date { v: String },
    /// Timestamp (UTC-normalised).
    Ts { v: String },
    /// Fiscal label.
    Fiscal { year: i32, quarter: Option<u8> },
    /// Duration literal.
    Dur { n: u32, unit: DUnit },
    /// Upper-case enum word (`FQ`, `LTM`, `BF1`, `M`, ...).
    Enum { v: String },
    /// Dotted name: field id, `let` binding, alias or parameter-enum word.
    Name { v: String },
    /// Call of a field, function or constructor.
    Call { name: String, args: Vec<Arg> },
    /// Metadata accessor `base.META`.
    Meta { base: Box<Expr>, meta: MetaKind },
    /// Unary minus.
    Neg { e: Box<Expr> },
    /// Logical not.
    Not { e: Box<Expr> },
    /// Binary operator.
    Bin {
        op: BinOp,
        l: Box<Expr>,
        r: Box<Expr>,
    },
    /// `e [not] in (lits)`.
    In {
        e: Box<Expr>,
        list: Vec<Expr>,
        neg: bool,
    },
    /// `e [not] between lo and hi`.
    Between {
        e: Box<Expr>,
        lo: Box<Expr>,
        hi: Box<Expr>,
        neg: bool,
    },
    /// `all` expanding-window marker.
    AllWindow,
    /// `(a, b, ...)` (only as a `by =` value).
    Tuple { items: Vec<Expr> },
}

/// Call argument.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "a", rename_all = "snake_case", deny_unknown_fields)]
pub enum Arg {
    /// Positional.
    Pos { e: Expr },
    /// `name = value`.
    Named {
        name: String,
        v: PValue,
        #[serde(skip)]
        span: Span,
    },
}

/// Named-parameter value.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "p", rename_all = "snake_case", deny_unknown_fields)]
pub enum PValue {
    /// `lo..hi`.
    Range {
        lo: RBound,
        hi: RBound,
        #[serde(skip)]
        span: Span,
    },
    /// Single date bound.
    Bound {
        b: DBound,
        #[serde(skip)]
        span: Span,
    },
    /// `none` / `prev[(n)]`.
    Fill {
        f: Fill,
        #[serde(skip)]
        span: Span,
    },
    /// Any expression.
    Expr { e: Expr },
}

impl PValue {
    /// Span of the value.
    #[must_use]
    pub fn span(&self) -> Span {
        match self {
            PValue::Range { span, .. } | PValue::Bound { span, .. } | PValue::Fill { span, .. } => {
                *span
            }
            PValue::Expr { e } => e.span,
        }
    }
}

/// Universe expression with span.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct UExpr {
    /// Node.
    pub kind: UKind,
    /// Source span.
    #[serde(skip)]
    pub span: Span,
}

/// Set operators.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SetOp {
    /// `+`
    Union,
    /// `&`
    Intersect,
    /// `-`
    Difference,
}

impl SetOp {
    /// SQQ spelling.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Union => "+",
            Self::Intersect => "&",
            Self::Difference => "-",
        }
    }
}

/// `all(...)` keyword argument.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct UKwarg {
    /// `asset_class | country | mic | currency | sector`.
    pub key: String,
    /// Accepted values.
    pub values: Vec<String>,
}

/// `all(...)` keys in canonical order.
pub const ALL_KWARGS: &[&str] = &["asset_class", "country", "mic", "currency", "sector"];

/// Universe nodes.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "u", rename_all = "snake_case", deny_unknown_fields)]
pub enum UKind {
    /// `ids("FIGI:..", ...)`.
    Ids { ids: Vec<String> },
    /// `members("IDX:..")`.
    Members { index: String },
    /// `watchlist("name")`.
    Watchlist { name: String },
    /// `saved("name")`.
    Saved { name: String },
    /// `screen(base, pred)`.
    Screen { base: Box<UExpr>, pred: Expr },
    /// `holdings("ODI:..|PORT:.." [, at = b])` (`portfolio("n")` canonicalises here).
    Holdings { holder: String, at: Option<DBound> },
    /// `peers("FIGI:.." [, scheme = s])` (scheme default `sector`).
    Peers { anchor: String, scheme: String },
    /// `all(k = v, ...)` (kwargs sorted canonically).
    All { kwargs: Vec<UKwarg> },
    /// `listing(u, mic = "..")`.
    Listing { base: Box<UExpr>, mic: String },
    /// `primary(u)`.
    Primary { base: Box<UExpr> },
    /// Set algebra.
    Set {
        op: SetOp,
        l: Box<UExpr>,
        r: Box<UExpr>,
    },
}

impl QueryAst {
    /// Canonical JSON (stable key order, compact, UTF-8).
    pub fn to_canonical_json(&self) -> QResult<String> {
        serde_json::to_string(self).map_err(|_| {
            QueryError::new(
                ErrorCode::InvalidAst,
                Span::default(),
                "AST is not serialisable (non-finite number?)",
            )
        })
    }

    /// Reads canonical AST JSON with the bounds of §4.6.12 (A1-r3 MF-7), on the compiler
    /// worker, in this order and before any recursive work:
    /// 1. byte length ≤ [`AST_JSON_MAX_BYTES`] (`E421`), checked before the text is copied;
    /// 2. an iterative pre-scan (no recursion, string contents skipped) of nesting depth ≤
    ///    [`AST_JSON_MAX_DEPTH`] and ≤ [`AST_JSON_MAX_VALUES`] values (`E421`, byte offset span);
    /// 3. `serde_json` deserialisation with its recursion limit disabled — the pre-scan already
    ///    bounds the depth — on the compiler worker ([`super::COMPILER_STACK_BYTES`]); a schema
    ///    mismatch fails `E405`;
    /// 4. [`super::validate::validate_ast`], the same pass as for parsed text: depth ≤ 64,
    ///    ≤ 20,000 nodes, the stage, list, argument and string caps, lexical rules, duplicate
    ///    `let` names, canonical timestamps, and the `let`-expansion bound;
    /// 5. canonical form: printing the AST as SQQ and parsing it back must give the same AST
    ///    (`E405` otherwise), so anything accepted here is something the text grammar
    ///    produces, and one query has one `query_hash`.
    pub fn from_json(json: &str) -> QResult<Self> {
        if json.len() > AST_JSON_MAX_BYTES {
            return Err(json_too_large(json.len()));
        }
        let json = json.to_owned();
        super::run_on_compiler(move || Self::from_json_on_current_thread(&json))
    }

    /// [`QueryAst::from_json`] on the calling thread (crate-internal).
    pub(crate) fn from_json_on_current_thread(json: &str) -> QResult<Self> {
        if json.len() > AST_JSON_MAX_BYTES {
            return Err(json_too_large(json.len()));
        }
        prescan_json(json.as_bytes())?;
        let mut de = serde_json::Deserializer::from_str(json);
        de.disable_recursion_limit();
        let invalid = |e: serde_json::Error| {
            QueryError::new(
                ErrorCode::InvalidAst,
                Span::default(),
                format!(
                    "AST JSON does not match {AST_VERSION} (line {}, column {})",
                    e.line(),
                    e.column()
                ),
            )
        };
        let ast = Self::deserialize(&mut de).map_err(invalid)?;
        de.end().map_err(invalid)?;
        super::validate::validate_ast(&ast)?;
        // Canonical form: the AST must be a fixed point of print → parse.
        let printed = query_to_sqq(&ast);
        let reparsed = super::parser::parse_canonical(&printed).map_err(|e| {
            QueryError::new(
                e.code,
                Span::default(),
                format!("AST JSON is not canonical SQQ: {}", e.message),
            )
        })?;
        if reparsed.to_canonical_json()? != ast.to_canonical_json()? {
            return Err(QueryError::new(
                ErrorCode::InvalidAst,
                Span::default(),
                "AST JSON is not in canonical form (printing and re-parsing it gives a different AST)",
            )
            .with_hint("build the AST with the SQQ parser or the SDK builder"));
        }
        Ok(ast)
    }

    /// `SHA-256(canonical AST JSON ‖ CATALOG_VERSION ‖ FUNCTIONS_VERSION)`.
    pub fn query_hash(&self) -> QResult<[u8; 32]> {
        let json = self.to_canonical_json()?;
        let mut h = Sha256::new();
        h.update(json.as_bytes());
        h.update(CATALOG_VERSION.as_bytes());
        h.update(FUNCTIONS_VERSION.as_bytes());
        let out = h.finalize();
        let mut arr = [0u8; 32];
        arr.copy_from_slice(&out);
        Ok(arr)
    }
}

/// Maximum canonical AST JSON size (§4.6.12, `E421`).
pub const AST_JSON_MAX_BYTES: usize = 256 * 1024;

fn json_too_large(len: usize) -> QueryError {
    QueryError::new(
        ErrorCode::AstInputTooLarge,
        Span::new(AST_JSON_MAX_BYTES, len),
        "AST JSON larger than 256 KiB",
    )
}
/// Maximum JSON values in canonical AST JSON (§4.6.12, `E421`).
pub const AST_JSON_MAX_VALUES: usize = 200_000;
/// `D_max`: the JSON nesting depth of the deepest canonical AST of depth 64 (§4.6.12, frozen
/// by the M1 implementer).
///
/// Derivation from the schema: the root expression object of a stage sits at JSON depth 4
/// (`QueryAst` object → `select`/`lets`/`wheres` array → item object → expression object);
/// the costliest step from an expression to a child expression is a named call argument —
/// `args` array, `Arg` object, `PValue` object, child expression object — i.e. 4 levels, so an
/// expression at AST depth 64 sits at most at 4 + 4 × 63 = 256; the deepest leaf payload below
/// an expression is a named range argument (`args`, `Arg`, `PValue`, `RBound`, `DBound`,
/// `rel` object) = 6 more. Universe terms cost 1 level each and share the depth budget.
/// Hence `D_max = 262`; `tests/query_ast_json.rs` builds that shape and checks it.
pub const AST_JSON_MAX_DEPTH: usize = 262;

fn too_large(at: usize, what: &str) -> QueryError {
    QueryError::new(
        ErrorCode::AstInputTooLarge,
        Span::new(at, at + 1),
        what.to_owned(),
    )
    .with_hint("canonical AST JSON is limited to 256 KiB, nesting depth 262 and 200,000 values")
}

/// Iterative pre-scan: JSON nesting depth and value count, string contents skipped. Malformed
/// JSON is left to the deserialiser (`E405`); this pass only enforces the bounds.
fn prescan_json(b: &[u8]) -> QResult<()> {
    let mut stack: Vec<u8> = Vec::new();
    let mut expect_key = false;
    let mut values = 0usize;
    let mut i = 0usize;
    while i < b.len() {
        let c = b[i];
        match c {
            b'"' => {
                let start = i;
                i += 1;
                while i < b.len() {
                    match b[i] {
                        b'\\' => i += 2,
                        b'"' => {
                            i += 1;
                            break;
                        }
                        _ => i += 1,
                    }
                }
                if expect_key && stack.last() == Some(&b'{') {
                    expect_key = false;
                } else {
                    values += 1;
                    if values > AST_JSON_MAX_VALUES {
                        return Err(too_large(start, "AST JSON with more than 200,000 values"));
                    }
                }
                continue;
            }
            b'{' | b'[' => {
                values += 1;
                if values > AST_JSON_MAX_VALUES {
                    return Err(too_large(i, "AST JSON with more than 200,000 values"));
                }
                if stack.len() >= AST_JSON_MAX_DEPTH {
                    return Err(too_large(i, "AST JSON nested deeper than 262 levels"));
                }
                stack.push(c);
                expect_key = c == b'{';
            }
            b'}' | b']' => {
                stack.pop();
                expect_key = false;
            }
            b',' => expect_key = stack.last() == Some(&b'{'),
            b':' | b' ' | b'\t' | b'\n' | b'\r' => {}
            _ => {
                let start = i;
                while i < b.len()
                    && !matches!(
                        b[i],
                        b',' | b'}'
                            | b']'
                            | b':'
                            | b' '
                            | b'\t'
                            | b'\n'
                            | b'\r'
                            | b'"'
                            | b'{'
                            | b'['
                    )
                {
                    i += 1;
                }
                values += 1;
                if values > AST_JSON_MAX_VALUES {
                    return Err(too_large(start, "AST JSON with more than 200,000 values"));
                }
                if i == start {
                    i += 1;
                }
                continue;
            }
        }
        i += 1;
    }
    Ok(())
}

// ---------------------------------------------------------------------------------------
// Printer: canonical SQQ text (round-trips through the parser to the same AST).
// ---------------------------------------------------------------------------------------

/// Writes a string literal with escapes.
pub fn write_str_lit(out: &mut String, s: &str) {
    out.push('"');
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            _ => out.push(c),
        }
    }
    out.push('"');
}

fn write_f64(out: &mut String, v: f64) {
    if v.is_finite() && v.fract() == 0.0 && v.abs() < 1e15 {
        // Keep the F64 kind on re-parse: `5.0`.
        let _ = write!(out, "{v:.1}");
    } else {
        let _ = write!(out, "{v:e}");
        if !out.contains('e') {
            out.push_str("e0");
        }
    }
}

impl fmt::Display for DBound {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            DBound::Date(d) | DBound::Ts(d) => f.write_str(d),
            DBound::Rel { n, unit } => {
                if *n < 0 {
                    write!(f, "-{}{}", n.unsigned_abs(), unit.as_str())
                } else if *n == 0 {
                    write!(f, "0{}", unit.as_str())
                } else {
                    write!(f, "+{}{}", n, unit.as_str())
                }
            }
        }
    }
}

impl fmt::Display for RBound {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            RBound::Date(d) => write!(f, "{d}"),
            RBound::Fiscal {
                year,
                quarter: Some(q),
            } => write!(f, "{year}Q{q}"),
            RBound::Fiscal {
                year,
                quarter: None,
            } => write!(f, "FY{year}"),
            RBound::Int(n) => write!(f, "{n}"),
        }
    }
}

impl fmt::Display for Fill {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Fill::None => f.write_str("none"),
            Fill::Prev(n) => write!(f, "prev({n})"),
        }
    }
}

/// Prints an expression as canonical SQQ.
#[must_use]
pub fn expr_to_sqq(e: &Expr) -> String {
    let mut s = String::new();
    write_expr(&mut s, e, 0);
    s
}

fn write_expr(out: &mut String, e: &Expr, min_prec: u8) {
    match &e.kind {
        ExprKind::Int { v } => {
            if *v < 0 {
                let _ = write!(out, "(-{})", v.unsigned_abs());
            } else {
                let _ = write!(out, "{v}");
            }
        }
        ExprKind::Num { v } => {
            if *v < 0.0 {
                out.push_str("(-");
                write_f64(out, -*v);
                out.push(')');
            } else {
                write_f64(out, *v);
            }
        }
        ExprKind::Str { v } => write_str_lit(out, v),
        ExprKind::Bool { v } => out.push_str(if *v { "true" } else { "false" }),
        ExprKind::Null => out.push_str("null"),
        ExprKind::Date { v } | ExprKind::Ts { v } | ExprKind::Enum { v } | ExprKind::Name { v } => {
            out.push_str(v)
        }
        ExprKind::Fiscal { year, quarter } => match quarter {
            Some(q) => {
                let _ = write!(out, "{year}Q{q}");
            }
            None => {
                let _ = write!(out, "FY{year}");
            }
        },
        ExprKind::Dur { n, unit } => {
            let _ = write!(out, "{n}{}", unit.as_str());
        }
        ExprKind::Call { name, args } => {
            out.push_str(name);
            out.push('(');
            for (i, a) in args.iter().enumerate() {
                if i > 0 {
                    out.push_str(", ");
                }
                match a {
                    Arg::Pos { e } => write_expr(out, e, 0),
                    Arg::Named { name, v, .. } => {
                        out.push_str(name);
                        out.push_str(" = ");
                        write_pvalue(out, v);
                    }
                }
            }
            out.push(')');
        }
        ExprKind::Meta { base, meta } => {
            write_expr(out, base, 10);
            out.push('.');
            out.push_str(meta.as_str());
        }
        ExprKind::Neg { e } => {
            let wrap = min_prec > 7;
            if wrap {
                out.push('(');
            }
            out.push('-');
            write_expr(out, e, 7);
            if wrap {
                out.push(')');
            }
        }
        ExprKind::Not { e } => {
            let wrap = min_prec > 3;
            if wrap {
                out.push('(');
            }
            out.push_str("not ");
            write_expr(out, e, 3);
            if wrap {
                out.push(')');
            }
        }
        ExprKind::Bin { op, l, r } => {
            let p = op.prec();
            let wrap = p < min_prec;
            if wrap {
                out.push('(');
            }
            // Left-assoc except `^` (right-assoc); comparisons are non-associative.
            let (lp, rp) = match op {
                BinOp::Pow => (p + 1, p),
                BinOp::Eq | BinOp::Ne | BinOp::Lt | BinOp::Le | BinOp::Gt | BinOp::Ge => {
                    (p + 1, p + 1)
                }
                _ => (p, p + 1),
            };
            write_expr(out, l, lp);
            out.push(' ');
            out.push_str(op.as_str());
            out.push(' ');
            write_expr(out, r, rp);
            if wrap {
                out.push(')');
            }
        }
        ExprKind::In { e, list, neg } => {
            let wrap = min_prec > 4;
            if wrap {
                out.push('(');
            }
            write_expr(out, e, 5);
            out.push_str(if *neg { " not in (" } else { " in (" });
            for (i, x) in list.iter().enumerate() {
                if i > 0 {
                    out.push_str(", ");
                }
                write_expr(out, x, 0);
            }
            out.push(')');
            if wrap {
                out.push(')');
            }
        }
        ExprKind::Between { e, lo, hi, neg } => {
            let wrap = min_prec > 4;
            if wrap {
                out.push('(');
            }
            write_expr(out, e, 5);
            out.push_str(if *neg { " not between " } else { " between " });
            write_expr(out, lo, 5);
            out.push_str(" and ");
            write_expr(out, hi, 5);
            if wrap {
                out.push(')');
            }
        }
        ExprKind::AllWindow => out.push_str("all"),
        ExprKind::Tuple { items } => {
            out.push('(');
            for (i, x) in items.iter().enumerate() {
                if i > 0 {
                    out.push_str(", ");
                }
                write_expr(out, x, 0);
            }
            out.push(')');
        }
    }
}

fn write_pvalue(out: &mut String, v: &PValue) {
    match v {
        PValue::Range { lo, hi, .. } => {
            let _ = write!(out, "{lo}..{hi}");
        }
        PValue::Bound { b, .. } => {
            let _ = write!(out, "{b}");
        }
        PValue::Fill { f, .. } => {
            let _ = write!(out, "{f}");
        }
        PValue::Expr { e } => write_expr(out, e, 0),
    }
}

/// Prints a universe expression as canonical SQQ.
#[must_use]
pub fn uexpr_to_sqq(u: &UExpr) -> String {
    let mut s = String::new();
    write_uexpr(&mut s, u, false);
    s
}

fn write_uexpr(out: &mut String, u: &UExpr, nested_right: bool) {
    match &u.kind {
        UKind::Ids { ids } => {
            out.push_str("ids(");
            for (i, id) in ids.iter().enumerate() {
                if i > 0 {
                    out.push_str(", ");
                }
                write_str_lit(out, id);
            }
            out.push(')');
        }
        UKind::Members { index } => {
            out.push_str("members(");
            write_str_lit(out, index);
            out.push(')');
        }
        UKind::Watchlist { name } => {
            out.push_str("watchlist(");
            write_str_lit(out, name);
            out.push(')');
        }
        UKind::Saved { name } => {
            out.push_str("saved(");
            write_str_lit(out, name);
            out.push(')');
        }
        UKind::Screen { base, pred } => {
            out.push_str("screen(");
            write_uexpr(out, base, false);
            out.push_str(", ");
            write_expr(out, pred, 0);
            out.push(')');
        }
        UKind::Holdings { holder, at } => {
            out.push_str("holdings(");
            write_str_lit(out, holder);
            if let Some(at) = at {
                let _ = write!(out, ", at = {at}");
            }
            out.push(')');
        }
        UKind::Peers { anchor, scheme } => {
            out.push_str("peers(");
            write_str_lit(out, anchor);
            out.push_str(", scheme = ");
            write_str_lit(out, scheme);
            out.push(')');
        }
        UKind::All { kwargs } => {
            out.push_str("all(");
            for (i, kw) in kwargs.iter().enumerate() {
                if i > 0 {
                    out.push_str(", ");
                }
                out.push_str(&kw.key);
                out.push_str(" = ");
                if kw.values.len() == 1 {
                    write_str_lit(out, &kw.values[0]);
                } else {
                    out.push('(');
                    for (j, v) in kw.values.iter().enumerate() {
                        if j > 0 {
                            out.push_str(", ");
                        }
                        write_str_lit(out, v);
                    }
                    out.push(')');
                }
            }
            out.push(')');
        }
        UKind::Listing { base, mic } => {
            out.push_str("listing(");
            write_uexpr(out, base, false);
            out.push_str(", mic = ");
            write_str_lit(out, mic);
            out.push(')');
        }
        UKind::Primary { base } => {
            out.push_str("primary(");
            write_uexpr(out, base, false);
            out.push(')');
        }
        UKind::Set { op, l, r } => {
            if nested_right {
                out.push('(');
            }
            write_uexpr(out, l, false);
            let _ = write!(out, " {} ", op.as_str());
            write_uexpr(out, r, true);
            if nested_right {
                out.push(')');
            }
        }
    }
}

/// Prints the whole query as canonical SQQ (stages in evaluation order).
#[must_use]
pub fn query_to_sqq(q: &QueryAst) -> String {
    let mut stages: Vec<String> = Vec::new();
    if let Some(a) = &q.as_of {
        let mut s = format!("as_of {} pit {}", a.ts, a.pit.as_str());
        if let Some(adj) = a.adjust {
            let _ = write!(s, " adjust {}", adj.as_str());
        }
        if let Some(c) = &a.currency {
            s.push_str(" currency ");
            write_str_lit(&mut s, c);
        }
        stages.push(s);
    }
    if let Some(d) = &q.dates {
        stages.push(format!(
            "dates {}..{} freq {} fill {}",
            d.lo,
            d.hi,
            d.freq.as_str(),
            d.fill
        ));
    }
    for l in &q.lets {
        stages.push(format!("let {} = {}", l.name, expr_to_sqq(&l.expr)));
    }
    if let Some(u) = &q.universe {
        stages.push(format!("universe {}", uexpr_to_sqq(u)));
    }
    for w in &q.wheres {
        stages.push(format!("where {}", expr_to_sqq(w)));
    }
    if let Some(g) = &q.group_by {
        stages.push(format!("group by {}", items_to_sqq(g)));
    }
    if !q.select.is_empty() {
        stages.push(format!("select {}", items_to_sqq(&q.select)));
    }
    if let Some(o) = &q.order {
        stages.push(format!(
            "order {} {}",
            expr_to_sqq(&o.expr),
            if o.desc { "desc" } else { "asc" }
        ));
    }
    if let Some(l) = q.limit {
        stages.push(format!("limit {l}"));
    }
    stages.push(format!(
        "shape {}",
        match q.shape {
            Shape::Long => "long",
            Shape::Wide => "wide",
        }
    ));
    if !q.options.is_empty() {
        let opts: Vec<String> = OPTION_VALUES
            .iter()
            .filter_map(|(k, _)| q.options.get(k).map(|v| format!("{k} = {v}")))
            .collect();
        stages.push(format!("options {}", opts.join(", ")));
    }
    stages.join(" | ")
}

fn items_to_sqq(items: &[Item]) -> String {
    items
        .iter()
        .map(|it| match &it.alias {
            Some(a) => format!("{a} = {}", expr_to_sqq(&it.expr)),
            None => expr_to_sqq(&it.expr),
        })
        .collect::<Vec<_>>()
        .join(", ")
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use super::*;

    #[test]
    fn prescan_counts_values_and_fails_e421_above_the_cap() {
        let at_cap = format!("[{}]", vec!["1"; AST_JSON_MAX_VALUES - 1].join(","));
        prescan_json(at_cap.as_bytes()).unwrap();
        let over = format!("[{}]", vec!["1"; AST_JSON_MAX_VALUES].join(","));
        let e = prescan_json(over.as_bytes()).unwrap_err();
        assert_eq!(e.code, ErrorCode::AstInputTooLarge, "{e}");
        assert!(e.message.contains("200,000"), "{e}");
        // Object keys are not values; string contents are skipped.
        let keys = format!(
            "{{{}}}",
            (0..AST_JSON_MAX_VALUES - 1)
                .map(|i| format!("\"k{i}\":1"))
                .collect::<Vec<_>>()
                .join(",")
        );
        prescan_json(keys.as_bytes()).unwrap();
        prescan_json(br#"["[[[[{{{{", "\"]]]]"]"#).unwrap();
    }
}
