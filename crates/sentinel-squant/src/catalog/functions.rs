//! Function registry `squant.functions.v1` (SPEC-0015 §4.5.2).
//!
//! Single source of truth for every function, universe constructor, stage keyword,
//! `options` key and metadata accessor the type checker accepts. The JSON export is
//! deterministic (sorted by `name`, stable key order) and cached in a `OnceLock`.

use std::sync::OnceLock;

use serde::Serialize;

use super::datasets::DatasetId;
use super::fields::CATALOG_VERSION;

/// Registry version (part of `query_hash`).
pub const FUNCTIONS_VERSION: &str = "squant.functions.v1";

/// Reduction / role axis of an entry.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Axis {
    /// Per instrument along time.
    Time,
    /// Per date across the universe.
    CrossSection,
    /// Element-wise.
    Scalar,
    /// Benchmark lookup.
    Lookup,
    /// Universe constructor.
    Universe,
    /// Pipeline stage.
    Stage,
    /// `options` key.
    OutputOption,
    /// Metadata accessor.
    Meta,
}

/// Parameter kinds of registry entries.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum FnParamType {
    /// F64 or I64.
    Num,
    /// Any value type.
    Any,
    /// Boolean.
    Bool,
    /// UTF-8 text.
    Utf8,
    /// Date.
    Date,
    /// Positive integer.
    Int,
    /// F64 constant.
    F64,
    /// `DURATION` or `all`.
    Window,
    /// Reducer name (`rolling`).
    Reducer,
    /// `key` or `(key, ...)`.
    By,
    /// String literal.
    String,
    /// Universe expression.
    Universe,
    /// Boolean predicate expression.
    Predicate,
    /// Date bound.
    Dbound,
    /// Stage-specific syntax.
    Syntax,
    /// Enumerated word.
    Word,
}

/// Return kinds.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ReturnType {
    F64,
    I64,
    Bool,
    Utf8,
    Date,
    Timestamp,
    /// Same type as the positional argument at this index.
    SameAsArg(usize),
    Universe,
    Stage,
}

impl ReturnType {
    fn json(self) -> String {
        match self {
            Self::F64 => "f64".to_owned(),
            Self::I64 => "i64".to_owned(),
            Self::Bool => "bool".to_owned(),
            Self::Utf8 => "utf8".to_owned(),
            Self::Date => "date".to_owned(),
            Self::Timestamp => "timestamp".to_owned(),
            Self::SameAsArg(i) => format!("same_as_arg({i})"),
            Self::Universe => "universe".to_owned(),
            Self::Stage => "stage".to_owned(),
        }
    }
}

/// A registry parameter.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FnParamDef {
    /// Name (`...` suffix = variadic).
    pub name: &'static str,
    /// Kind.
    pub ty: FnParamType,
    /// Required.
    pub required: bool,
    /// Default (SQQ spelling).
    pub default: Option<&'static str>,
    /// Documentation.
    pub doc: &'static str,
}

/// A usage example (complete SQQ expression or query).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FnExample {
    /// SQQ text.
    pub sqq: &'static str,
    /// What it shows.
    pub doc: &'static str,
}

/// A registry entry.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FunctionDef {
    /// Name (`ts.avg`, `holdings`, `group by`, `options.nulls`, `.known_at`, `abs`).
    pub name: &'static str,
    /// Namespace.
    pub namespace: &'static str,
    /// Axis.
    pub axis: Axis,
    /// Parameters.
    pub params: &'static [FnParamDef],
    /// Return type.
    pub returns: ReturnType,
    /// Canonical target of an alias.
    pub alias_of: Option<&'static str>,
    /// Datasets that gate it.
    pub datasets: &'static [DatasetId],
    /// One-line PIT statement (§4.7.1).
    pub pit: &'static str,
    /// Documentation.
    pub doc: &'static str,
    /// Examples.
    pub examples: &'static [FnExample],
}

const fn req(name: &'static str, ty: FnParamType, doc: &'static str) -> FnParamDef {
    FnParamDef {
        name,
        ty,
        required: true,
        default: None,
        doc,
    }
}

const fn opt(
    name: &'static str,
    ty: FnParamType,
    default: Option<&'static str>,
    doc: &'static str,
) -> FnParamDef {
    FnParamDef {
        name,
        ty,
        required: false,
        default,
        doc,
    }
}

const fn ex(sqq: &'static str, doc: &'static str) -> FnExample {
    FnExample { sqq, doc }
}

use Axis as A;
use FnParamType as T;
use ReturnType as R;

const X_NUM: FnParamDef = req("x", T::Num, "input expression");
const X_ANY: FnParamDef = req("x", T::Any, "input expression");
const Y_NUM: FnParamDef = req("y", T::Num, "second input expression");
const W: FnParamDef = req(
    "w",
    T::Window,
    "trailing window: a duration (`20B`, `3M`, `1Y`) or `all`",
);
const BY: FnParamDef = opt(
    "by",
    T::By,
    None,
    "group key or tuple of keys; the cross-section is taken within each group",
);
const BY_REQ: FnParamDef = req("by", T::By, "group key or tuple of keys");

const fn min_obs(default: &'static str) -> FnParamDef {
    opt(
        "min_obs",
        T::Int,
        Some(default),
        "fewer non-null observations in the window yield null",
    )
}

const PIT_WIN: &str = "each observation t in (d - w, d] is taken as known at the cut-off of d; adjustment-sensitive levels are back-adjusted relative to d with events known by then (pit fixed: as known at as_of)";
const PIT_SERIES: &str = "each evaluation step uses values as known at that step's own cut-off; returns apply the adjustment event by event (pit fixed: as known at as_of)";
const PIT_XS: &str = "membership and inputs at d with the cut-off of d (pit fixed: as_of); inside ts.* windows and step functions: membership valid at each observation t, as known at the cut-off of d";
const PIT_SCALAR: &str = "element-wise; no point-in-time effect beyond its arguments";
const PIT_OF: &str = "x's own point-in-time rule, evaluated for the looked-up instrument at d";
const PIT_STAGE: &str =
    "evaluated per date d with the cut-off of d; never reads a row known after the cut-off";
const PIT_OPTION: &str = "presentation only; no point-in-time effect";
const PIT_META: &str =
    "metadata of the row that supplied the value at d, so known_at <= cut-off by construction";

const P_TS_WIN_1: &[FnParamDef] = &[X_NUM, W, min_obs("1")];
const P_TS_WIN_2: &[FnParamDef] = &[X_NUM, W, min_obs("2")];
const P_TS_WIN_3: &[FnParamDef] = &[X_NUM, W, min_obs("3")];
const P_TS_WIN_4: &[FnParamDef] = &[X_NUM, W, min_obs("4")];
const P_TS_ANY_W: &[FnParamDef] = &[X_ANY, W];
const P_TS_QUANT: &[FnParamDef] = &[
    X_NUM,
    req("q", T::F64, "quantile in [0, 1]"),
    W,
    min_obs("1"),
];
const P_TS_CUM: &[FnParamDef] = &[X_NUM];
const P_TS_LAG: &[FnParamDef] = &[X_ANY, req("n", T::Int, "evaluation steps back")];
const P_TS_DIFF: &[FnParamDef] = &[X_NUM, opt("n", T::Int, Some("1"), "evaluation steps back")];
const P_TS_RET: &[FnParamDef] = &[
    req("n", T::Int, "evaluation steps"),
    opt("x", T::Num, Some("px.close"), "price series"),
];
const P_TS_CUMRET: &[FnParamDef] = &[opt("x", T::Num, Some("px.return"), "return series")];
const P_TS_EWM: &[FnParamDef] = &[
    X_NUM,
    req("halflife", T::Int, "half-life in evaluation steps"),
];
const P_TS_PAIR_XY: &[FnParamDef] = &[X_NUM, Y_NUM, W, min_obs("2")];
const P_TS_PAIR_YX: &[FnParamDef] = &[
    req("y", T::Num, "dependent series"),
    req("x", T::Num, "explanatory series"),
    W,
    min_obs("2"),
];
const P_ROLLING: &[FnParamDef] = &[
    X_NUM,
    W,
    req(
        "R",
        T::Reducer,
        "avg, sum, min, max, median, std, var, skew, kurt, first, last, count, product, cagr",
    ),
    opt(
        "min_obs",
        T::Int,
        None,
        "minimum observations (reducer default)",
    ),
];
const P_ROLLING_N: &[FnParamDef] = &[X_NUM, req("n", T::Int, "window in weekdays")];

const P_XS: &[FnParamDef] = &[X_NUM, BY];
const P_XS_ANY: &[FnParamDef] = &[X_ANY, BY];
const P_XS_WINS: &[FnParamDef] = &[X_NUM, req("p", T::F64, "tail fraction in (0, 0.5)"), BY];
const P_XS_BUCKET: &[FnParamDef] = &[X_NUM, req("n", T::Int, "number of buckets (>= 2)"), BY];
const P_XS_NEUT: &[FnParamDef] = &[X_NUM, BY_REQ];
const P_XS_TOP: &[FnParamDef] = &[X_NUM, req("n", T::Int, "number of instruments"), BY];
const P_XS_QUANT: &[FnParamDef] = &[X_NUM, req("q", T::F64, "quantile in [0, 1]"), BY];
const P_XS_WAVG: &[FnParamDef] = &[X_NUM, req("w", T::Num, "weights"), BY];
const P_XS_PAIR: &[FnParamDef] = &[X_NUM, Y_NUM, BY];

const P_OF: &[FnParamDef] = &[
    req(
        "id",
        T::String,
        "`\"FIGI:...\"` literal of the looked-up instrument",
    ),
    X_ANY,
];

const P_S1: &[FnParamDef] = &[X_NUM];
const P_S2: &[FnParamDef] = &[
    req("a", T::Num, "first operand"),
    req("b", T::Num, "second operand"),
];
const P_ROUND: &[FnParamDef] = &[
    X_NUM,
    opt(
        "digits",
        T::Int,
        Some("0"),
        "decimal digits (half away from zero)",
    ),
];
const P_CLIP: &[FnParamDef] = &[
    X_NUM,
    req("lo", T::Num, "lower bound"),
    req("hi", T::Num, "upper bound"),
];
const P_VAR_NUM: &[FnParamDef] = &[
    req("a", T::Num, "first value"),
    req("b", T::Num, "second value"),
    opt("rest...", T::Num, None, "more values"),
];
const P_VAR_ANY: &[FnParamDef] = &[
    req("a", T::Any, "first value"),
    req("b", T::Any, "second value"),
    opt("rest...", T::Any, None, "more values"),
];
const P_IF: &[FnParamDef] = &[
    req("cond", T::Bool, "condition"),
    req("a", T::Any, "value when true (may be null)"),
    req("b", T::Any, "value when false or null (may be null)"),
];
const P_ISNULL: &[FnParamDef] = &[X_ANY];
const P_STR1: &[FnParamDef] = &[req("s", T::Utf8, "text")];
const P_STR2: &[FnParamDef] = &[
    req("s", T::Utf8, "text"),
    req("sub", T::Utf8, "searched text"),
];
const P_CONCAT: &[FnParamDef] = &[
    req("a", T::Utf8, "first text"),
    req("b", T::Utf8, "second text"),
    opt("rest...", T::Utf8, None, "more text"),
];
const P_DATE1: &[FnParamDef] = &[req("d", T::Date, "date")];
const P_DATE2: &[FnParamDef] = &[
    req("a", T::Date, "start date"),
    req("b", T::Date, "end date"),
];
const P_NONE: &[FnParamDef] = &[];

const P_U_IDS: &[FnParamDef] = &[req(
    "ids...",
    T::String,
    "`FIGI:`, `LEI:` or `ODI:` literals",
)];
const P_U_MEMBERS: &[FnParamDef] = &[req("index", T::String, "`IDX:<index_id>` literal")];
const P_U_NAME: &[FnParamDef] = &[req("name", T::String, "name")];
const P_U_SCREEN: &[FnParamDef] = &[
    req("base", T::Universe, "base universe"),
    req("pred", T::Predicate, "predicate; xs.* range over base"),
];
const P_U_HOLDINGS: &[FnParamDef] = &[
    req("holder", T::String, "`ODI:<holder>` or `PORT:<portfolio>`"),
    opt(
        "at",
        T::Dbound,
        None,
        "disclosure/position date (default: each evaluation date)",
    ),
];
const P_U_PEERS: &[FnParamDef] = &[
    req("anchor", T::String, "`FIGI:` literal of the anchor"),
    opt(
        "scheme",
        T::String,
        Some("\"sector\""),
        "`\"sector\"` or `\"curated:<id>\"`",
    ),
];
const P_U_ALL: &[FnParamDef] = &[
    opt("asset_class", T::String, None, "value or (values)"),
    opt("country", T::String, None, "value or (values)"),
    opt("mic", T::String, None, "value or (values)"),
    opt("currency", T::String, None, "value or (values)"),
    opt("sector", T::String, None, "value or (values)"),
];
const P_U_LISTING: &[FnParamDef] = &[
    req("u", T::Universe, "universe"),
    req("mic", T::String, "listing MIC"),
];
const P_U_PRIMARY: &[FnParamDef] = &[req("u", T::Universe, "universe")];

const P_STAGE: &[FnParamDef] = &[req("body", T::Syntax, "stage body (see grammar)")];
const P_OPTION: &[FnParamDef] = &[req("value", T::Word, "option value")];

const DS_EM: &[DatasetId] = &[DatasetId::EntityMap];

macro_rules! f {
    ($name:literal, $ns:literal, $axis:expr, $params:expr, $ret:expr, $doc:literal, $pit:expr, [$($ex:expr),+ $(,)?]) => {
        FunctionDef {
            name: $name,
            namespace: $ns,
            axis: $axis,
            params: $params,
            returns: $ret,
            alias_of: None,
            datasets: &[],
            pit: $pit,
            doc: $doc,
            examples: &[$($ex),+],
        }
    };
}

macro_rules! alias {
    ($name:literal, $target:literal, $ns:literal, $axis:expr, $params:expr, $ret:expr, $pit:expr, $ex:literal) => {
        FunctionDef {
            name: $name,
            namespace: $ns,
            axis: $axis,
            params: $params,
            returns: $ret,
            alias_of: Some($target),
            datasets: &[],
            pit: $pit,
            doc: concat!(
                "Permanent alias of `",
                $target,
                "` (canonicalised in the AST)."
            ),
            examples: &[ex(
                $ex,
                "alias spelling; identical query_hash to the namespaced form",
            )],
        }
    };
}

macro_rules! uni {
    ($name:literal, $params:expr, $ds:expr, $doc:literal, $pit:literal, $ex:literal) => {
        FunctionDef {
            name: $name,
            namespace: "universe",
            axis: A::Universe,
            params: $params,
            returns: R::Universe,
            alias_of: None,
            datasets: $ds,
            pit: $pit,
            doc: $doc,
            examples: &[ex($ex, "complete query")],
        }
    };
}

macro_rules! stage {
    ($name:literal, $doc:literal, $ex:literal) => {
        FunctionDef {
            name: $name,
            namespace: "stage",
            axis: A::Stage,
            params: P_STAGE,
            returns: R::Stage,
            alias_of: None,
            datasets: &[],
            pit: PIT_STAGE,
            doc: $doc,
            examples: &[ex($ex, "complete query")],
        }
    };
}

macro_rules! option {
    ($name:literal, $doc:literal, $ex:literal) => {
        FunctionDef {
            name: $name,
            namespace: "option",
            axis: A::OutputOption,
            params: P_OPTION,
            returns: R::Stage,
            alias_of: None,
            datasets: &[],
            pit: PIT_OPTION,
            doc: $doc,
            examples: &[ex($ex, "complete query")],
        }
    };
}

macro_rules! meta {
    ($name:literal, $ret:expr, $doc:literal, $ex:literal) => {
        FunctionDef {
            name: $name,
            namespace: "meta",
            axis: A::Meta,
            params: P_NONE,
            returns: $ret,
            alias_of: None,
            datasets: &[],
            pit: PIT_META,
            doc: $doc,
            examples: &[ex($ex, "accessor on a field reference")],
        }
    };
}

static FUNCTIONS: &[FunctionDef] = &[
    // ---- time axis -----------------------------------------------------------------------
    f!("ts.avg", "ts", A::Time, P_TS_WIN_1, R::F64, "Mean of non-null observations in the trailing window.", PIT_WIN,
        [ex("ts.avg(px.close, 20B)", "20-weekday moving average")]),
    f!("ts.sum", "ts", A::Time, P_TS_WIN_1, R::F64, "Sum of non-null observations in the trailing window.", PIT_WIN,
        [ex("ts.sum(px.volume, 1M)", "one-month traded volume")]),
    f!("ts.min", "ts", A::Time, P_TS_WIN_1, R::F64, "Minimum in the trailing window.", PIT_WIN,
        [ex("ts.min(px.low, 52W)", "52-week low")]),
    f!("ts.max", "ts", A::Time, P_TS_WIN_1, R::F64, "Maximum in the trailing window.", PIT_WIN,
        [ex("ts.max(px.high, all)", "expanding maximum")]),
    f!("ts.median", "ts", A::Time, P_TS_WIN_1, R::F64, "Median (midpoint of the two middles) in the trailing window.", PIT_WIN,
        [ex("ts.median(px.turnover, 63B)", "median turnover over 63 weekdays")]),
    f!("ts.std", "ts", A::Time, P_TS_WIN_2, R::F64, "Sample standard deviation (ddof = 1).", PIT_WIN,
        [ex("ts.std(px.return, 63B)", "quarterly realised volatility (not annualised)")]),
    f!("ts.var", "ts", A::Time, P_TS_WIN_2, R::F64, "Sample variance (ddof = 1).", PIT_WIN,
        [ex("ts.var(px.return, 63B)", "return variance")]),
    f!("ts.skew", "ts", A::Time, P_TS_WIN_3, R::F64, "Adjusted Fisher-Pearson skewness.", PIT_WIN,
        [ex("ts.skew(px.return, 1Y)", "one-year return skewness")]),
    f!("ts.kurt", "ts", A::Time, P_TS_WIN_4, R::F64, "Excess kurtosis (bias-corrected).", PIT_WIN,
        [ex("ts.kurt(px.return, 1Y)", "one-year excess kurtosis")]),
    f!("ts.quantile", "ts", A::Time, P_TS_QUANT, R::F64, "Quantile with linear interpolation.", PIT_WIN,
        [ex("ts.quantile(px.return, 0.05, 1Y)", "historical 5% return quantile")]),
    f!("ts.first", "ts", A::Time, P_TS_ANY_W, R::SameAsArg(0), "First non-null observation in the window.", PIT_WIN,
        [ex("ts.first(px.close, 5B)", "close five weekdays ago or the first available since")]),
    f!("ts.last", "ts", A::Time, P_TS_ANY_W, R::SameAsArg(0), "Last non-null observation in the window.", PIT_WIN,
        [ex("ts.last(px.close, 5B)", "latest close within a week")]),
    f!("ts.count", "ts", A::Time, P_TS_ANY_W, R::I64, "Count of non-null observations in the window.", PIT_WIN,
        [ex("ts.count(px.close, 1M)", "bars in the last month")]),
    f!("ts.product", "ts", A::Time, P_TS_WIN_1, R::F64, "Product of observations in the window.", PIT_WIN,
        [ex("ts.product(1 + px.return, 1Y) - 1", "one-year compounded return")]),
    f!("ts.cagr", "ts", A::Time, P_TS_WIN_1, R::F64, "(last/first)^(365.25/days) - 1 between the first and last non-null observations; null if first <= 0 or days = 0.", PIT_WIN,
        [ex("ts.cagr(px.close, 3Y)", "three-year compound growth of the close")]),
    f!("ts.cumsum", "ts", A::Time, P_TS_CUM, R::F64, "Cumulative sum from the item's first evaluation date.", PIT_SERIES,
        [ex("ts.cumsum(px.return)", "running sum of returns")]),
    f!("ts.cumprod", "ts", A::Time, P_TS_CUM, R::F64, "Cumulative product from the item's first evaluation date.", PIT_SERIES,
        [ex("ts.cumprod(1 + px.return)", "growth of one unit")]),
    f!("ts.cummax", "ts", A::Time, P_TS_CUM, R::F64, "Running maximum from the item's first evaluation date.", PIT_SERIES,
        [ex("ts.cummax(px.close)", "running peak")]),
    f!("ts.cummin", "ts", A::Time, P_TS_CUM, R::F64, "Running minimum from the item's first evaluation date.", PIT_SERIES,
        [ex("ts.cummin(px.close)", "running trough")]),
    f!("ts.lag", "ts", A::Time, P_TS_LAG, R::SameAsArg(0), "Value n evaluation steps earlier.", PIT_SERIES,
        [ex("ts.lag(px.close, 1)", "previous step's close")]),
    f!("ts.diff", "ts", A::Time, P_TS_DIFF, R::F64, "x - lag(x, n).", PIT_SERIES,
        [ex("ts.diff(px.close, 1)", "change since the previous step")]),
    f!("ts.pct_change", "ts", A::Time, P_TS_DIFF, R::F64, "x / lag(x, n) - 1.", PIT_SERIES,
        [ex("ts.pct_change(est.eps(offset = 1), 3)", "three-step EPS revision")]),
    f!("ts.ret", "ts", A::Time, P_TS_RET, R::F64, "Price return over n steps under the query adjustment (adjustment-sensitive).", PIT_SERIES,
        [ex("ts.ret(21)", "21-step return of the close")]),
    f!("ts.cumret", "ts", A::Time, P_TS_CUMRET, R::F64, "Product of (1 + x) minus 1 from the first evaluation date.", PIT_SERIES,
        [ex("ts.cumret()", "cumulative return since the first date")]),
    f!("ts.ewm", "ts", A::Time, P_TS_EWM, R::F64, "Exponentially weighted mean over evaluation steps (adjust = true).", PIT_SERIES,
        [ex("ts.ewm(px.return, 10)", "EWMA with a 10-step half-life")]),
    f!("ts.corr", "ts", A::Time, P_TS_PAIR_XY, R::F64, "Pearson correlation on pairwise-complete observations.", PIT_WIN,
        [ex("ts.corr(px.return, of(\"FIGI:BBG00SQBNCH5\", px.return), 126B)", "correlation with a benchmark")]),
    f!("ts.cov", "ts", A::Time, P_TS_PAIR_XY, R::F64, "Sample covariance on pairwise-complete observations.", PIT_WIN,
        [ex("ts.cov(px.return, of(\"FIGI:BBG00SQBNCH5\", px.return), 126B)", "covariance with a benchmark")]),
    f!("ts.beta", "ts", A::Time, P_TS_PAIR_YX, R::F64, "OLS slope of y on x.", PIT_WIN,
        [ex("ts.beta(px.return, of(\"FIGI:BBG00SQBNCH5\", px.return), 252B)", "one-year beta to a benchmark")]),
    f!("ts.alpha", "ts", A::Time, P_TS_PAIR_YX, R::F64, "OLS intercept of y on x (per observation period).", PIT_WIN,
        [ex("ts.alpha(px.return, of(\"FIGI:BBG00SQBNCH5\", px.return), 252B)", "daily alpha")]),
    f!("ts.rsq", "ts", A::Time, P_TS_PAIR_YX, R::F64, "R-squared of the OLS fit of y on x.", PIT_WIN,
        [ex("ts.rsq(px.return, of(\"FIGI:BBG00SQBNCH5\", px.return), 252B)", "explained variance")]),
    f!("rolling", "ts", A::Time, P_ROLLING, R::F64, "Generic window reducer; canonicalised to ts.R(x, w).", PIT_WIN,
        [ex("rolling(px.return, 63B, std)", "same as ts.std(px.return, 63B)")]),
    // ---- cross-section axis --------------------------------------------------------------
    f!("xs.rank", "xs", A::CrossSection, P_XS, R::F64, "Ascending rank, ties averaged, 1-based.", PIT_XS,
        [ex("xs.rank(val.pe)", "rank by P/E")]),
    f!("xs.pct_rank", "xs", A::CrossSection, P_XS, R::F64, "Rank divided by the non-null count.", PIT_XS,
        [ex("xs.pct_rank(qual.roe, by = ref.sector)", "percentile within sector")]),
    f!("xs.zscore", "xs", A::CrossSection, P_XS, R::F64, "(x - mean) / std (ddof = 1).", PIT_XS,
        [ex("xs.zscore(qual.roe, by = ref.sector)", "sector-relative z-score")]),
    f!("xs.demean", "xs", A::CrossSection, P_XS, R::F64, "x - mean.", PIT_XS,
        [ex("xs.demean(px.return)", "excess over the universe mean")]),
    f!("xs.winsorize", "xs", A::CrossSection, P_XS_WINS, R::F64, "Clip at the p and 1 - p quantiles (linear).", PIT_XS,
        [ex("xs.winsorize(val.pe, 0.05)", "5% winsorised P/E")]),
    f!("xs.bucket", "xs", A::CrossSection, P_XS_BUCKET, R::I64, "Equal-count buckets 1..n.", PIT_XS,
        [ex("xs.bucket(mkt.market_cap, 5)", "size quintile")]),
    f!("xs.neutralize", "xs", A::CrossSection, P_XS_NEUT, R::F64, "Residual of x on group dummies (x - group mean).", PIT_XS,
        [ex("xs.neutralize(px.return, by = ref.sector)", "sector-neutral return")]),
    f!("xs.top", "xs", A::CrossSection, P_XS_TOP, R::Bool, "True for the n largest (ties: FIGI ascending).", PIT_XS,
        [ex("xs.top(mkt.market_cap, 10)", "ten largest names")]),
    f!("xs.bottom", "xs", A::CrossSection, P_XS_TOP, R::Bool, "True for the n smallest (ties: FIGI ascending).", PIT_XS,
        [ex("xs.bottom(val.pe, 10)", "ten cheapest names")]),
    f!("xs.avg", "xs", A::CrossSection, P_XS, R::F64, "Mean across the universe (broadcast, or one row per group).", PIT_XS,
        [ex("xs.avg(px.return)", "universe mean return")]),
    f!("xs.sum", "xs", A::CrossSection, P_XS, R::F64, "Sum across the universe.", PIT_XS,
        [ex("xs.sum(mkt.market_cap, by = ref.sector)", "sector capitalisation")]),
    f!("xs.median", "xs", A::CrossSection, P_XS, R::F64, "Median across the universe.", PIT_XS,
        [ex("xs.median(val.pe)", "universe median P/E")]),
    f!("xs.min", "xs", A::CrossSection, P_XS, R::F64, "Minimum across the universe.", PIT_XS,
        [ex("xs.min(px.return)", "worst return")]),
    f!("xs.max", "xs", A::CrossSection, P_XS, R::F64, "Maximum across the universe.", PIT_XS,
        [ex("xs.max(px.return)", "best return")]),
    f!("xs.std", "xs", A::CrossSection, P_XS, R::F64, "Sample standard deviation across the universe.", PIT_XS,
        [ex("xs.std(px.return)", "return dispersion")]),
    f!("xs.var", "xs", A::CrossSection, P_XS, R::F64, "Sample variance across the universe.", PIT_XS,
        [ex("xs.var(px.return)", "return variance")]),
    f!("xs.skew", "xs", A::CrossSection, P_XS, R::F64, "Skewness across the universe.", PIT_XS,
        [ex("xs.skew(px.return)", "cross-sectional skew")]),
    f!("xs.kurt", "xs", A::CrossSection, P_XS, R::F64, "Excess kurtosis across the universe.", PIT_XS,
        [ex("xs.kurt(px.return)", "cross-sectional kurtosis")]),
    f!("xs.count", "xs", A::CrossSection, P_XS_ANY, R::I64, "Non-null count across the universe.", PIT_XS,
        [ex("xs.count(val.pe)", "names with a P/E")]),
    f!("xs.quantile", "xs", A::CrossSection, P_XS_QUANT, R::F64, "Quantile across the universe (linear).", PIT_XS,
        [ex("xs.quantile(val.pe, 0.9)", "90th percentile P/E")]),
    f!("xs.wavg", "xs", A::CrossSection, P_XS_WAVG, R::F64, "Weighted mean over rows where both are non-null.", PIT_XS,
        [ex("xs.wavg(px.return, mkt.market_cap)", "cap-weighted return")]),
    f!("xs.corr", "xs", A::CrossSection, P_XS_PAIR, R::F64, "Correlation across instruments at the date.", PIT_XS,
        [ex("xs.corr(val.pe, qual.roe)", "P/E vs ROE correlation")]),
    f!("xs.cov", "xs", A::CrossSection, P_XS_PAIR, R::F64, "Covariance across instruments at the date.", PIT_XS,
        [ex("xs.cov(val.pe, qual.roe)", "P/E vs ROE covariance")]),
    // ---- lookup --------------------------------------------------------------------------
    f!("of", "lookup", A::Lookup, P_OF, R::SameAsArg(1), "Evaluates x for one instrument and broadcasts it to every row of the date.", PIT_OF,
        [ex("of(\"FIGI:BBG00SQBNCH5\", px.return)", "benchmark return")]),
    // ---- scalar --------------------------------------------------------------------------
    f!("abs", "scalar", A::Scalar, P_S1, R::F64, "Absolute value.", PIT_SCALAR, [ex("abs(px.return)", "magnitude")]),
    f!("sign", "scalar", A::Scalar, P_S1, R::F64, "Sign (-1, 0, 1).", PIT_SCALAR, [ex("sign(px.return)", "direction")]),
    f!("sqrt", "scalar", A::Scalar, P_S1, R::F64, "Square root.", PIT_SCALAR, [ex("sqrt(ts.var(px.return, 1Y))", "volatility")]),
    f!("exp", "scalar", A::Scalar, P_S1, R::F64, "Exponential.", PIT_SCALAR, [ex("exp(ts.sum(log(1 + px.return), 1Y))", "compounded growth")]),
    f!("log", "scalar", A::Scalar, P_S1, R::F64, "Natural logarithm.", PIT_SCALAR, [ex("log(mkt.market_cap)", "log size")]),
    f!("log10", "scalar", A::Scalar, P_S1, R::F64, "Base-10 logarithm.", PIT_SCALAR, [ex("log10(px.turnover)", "turnover order of magnitude")]),
    f!("ceil", "scalar", A::Scalar, P_S1, R::F64, "Smallest integer value not below x.", PIT_SCALAR, [ex("ceil(px.close)", "rounded up")]),
    f!("floor", "scalar", A::Scalar, P_S1, R::F64, "Largest integer value not above x.", PIT_SCALAR, [ex("floor(px.close)", "rounded down")]),
    f!("round", "scalar", A::Scalar, P_ROUND, R::F64, "Round half away from zero.", PIT_SCALAR, [ex("round(val.pe, 1)", "one decimal")]),
    f!("mod", "scalar", A::Scalar, P_S2, R::F64, "Remainder with the sign of the dividend.", PIT_SCALAR, [ex("mod(px.volume, 100)", "odd lot")]),
    f!("pow", "scalar", A::Scalar, P_S2, R::F64, "a raised to b (same as `^`).", PIT_SCALAR, [ex("pow(1 + px.return, 252)", "annualised growth")]),
    f!("clip", "scalar", A::Scalar, P_CLIP, R::F64, "Clamp x to [lo, hi].", PIT_SCALAR, [ex("clip(val.pe, 0, 100)", "bounded P/E")]),
    f!("least", "scalar", A::Scalar, P_VAR_NUM, R::F64, "Smallest non-null argument.", PIT_SCALAR, [ex("least(px.open, px.close)", "lower of open and close")]),
    f!("greatest", "scalar", A::Scalar, P_VAR_NUM, R::F64, "Largest non-null argument.", PIT_SCALAR, [ex("greatest(px.open, px.close)", "higher of open and close")]),
    f!("coalesce", "scalar", A::Scalar, P_VAR_ANY, R::SameAsArg(0), "First non-null argument.", PIT_SCALAR, [ex("coalesce(val.pe, 0)", "default value")]),
    f!("if_else", "scalar", A::Scalar, P_IF, R::SameAsArg(1), "a when cond is true, else b.", PIT_SCALAR, [ex("if_else(val.pe > 0, val.pe, null)", "masking idiom")]),
    f!("is_null", "scalar", A::Scalar, P_ISNULL, R::Bool, "True when x is null.", PIT_SCALAR, [ex("is_null(val.pe)", "missing P/E")]),
    f!("lower", "string", A::Scalar, P_STR1, R::Utf8, "Lower-case text.", PIT_SCALAR, [ex("lower(ref.name)", "normalised name")]),
    f!("upper", "string", A::Scalar, P_STR1, R::Utf8, "Upper-case text.", PIT_SCALAR, [ex("upper(ref.name)", "upper-case name")]),
    f!("len", "string", A::Scalar, P_STR1, R::I64, "Length in characters.", PIT_SCALAR, [ex("len(ref.name)", "name length")]),
    f!("contains", "string", A::Scalar, P_STR2, R::Bool, "Substring test (no regular expressions).", PIT_SCALAR, [ex("contains(lower(ref.name), \"energia\")", "name filter")]),
    f!("starts_with", "string", A::Scalar, P_STR2, R::Bool, "Prefix test.", PIT_SCALAR, [ex("starts_with(ref.mic, \"BV\")", "MIC prefix")]),
    f!("ends_with", "string", A::Scalar, P_STR2, R::Bool, "Suffix test.", PIT_SCALAR, [ex("ends_with(ref.name, \"SA\")", "name suffix")]),
    f!("concat", "string", A::Scalar, P_CONCAT, R::Utf8, "Concatenation of texts.", PIT_SCALAR, [ex("concat(ref.country, ref.sector)", "combined key")]),
    f!("year", "date", A::Scalar, P_DATE1, R::I64, "Calendar year.", PIT_SCALAR, [ex("year(eval_date())", "evaluation year")]),
    f!("quarter", "date", A::Scalar, P_DATE1, R::I64, "Calendar quarter 1..4.", PIT_SCALAR, [ex("quarter(px.close.date)", "quarter of the bar")]),
    f!("month", "date", A::Scalar, P_DATE1, R::I64, "Month 1..12.", PIT_SCALAR, [ex("month(eval_date())", "evaluation month")]),
    f!("day", "date", A::Scalar, P_DATE1, R::I64, "Day of month.", PIT_SCALAR, [ex("day(eval_date())", "day of month")]),
    f!("weekday", "date", A::Scalar, P_DATE1, R::I64, "ISO weekday (1 = Monday ... 7 = Sunday).", PIT_SCALAR, [ex("weekday(eval_date())", "weekday number")]),
    f!("days_between", "date", A::Scalar, P_DATE2, R::I64, "b - a in days.", PIT_SCALAR, [ex("days_between(fa.revenue.period_end, eval_date())", "age of the latest period")]),
    f!("eval_date", "date", A::Scalar, P_NONE, R::Date, "The evaluation date d.", "returns d; reads no data", [ex("eval_date()", "evaluation date")]),
    // ---- aliases (permanent, single-axis) ------------------------------------------------
    alias!("lag", "ts.lag", "ts", A::Time, P_TS_LAG, R::SameAsArg(0), PIT_SERIES, "lag(px.close, 1)"),
    alias!("diff", "ts.diff", "ts", A::Time, P_TS_DIFF, R::F64, PIT_SERIES, "diff(px.close, 1)"),
    alias!("pct_change", "ts.pct_change", "ts", A::Time, P_TS_DIFF, R::F64, PIT_SERIES, "pct_change(px.close, 5)"),
    alias!("ret", "ts.ret", "ts", A::Time, P_TS_RET, R::F64, PIT_SERIES, "ret(21)"),
    alias!("cumret", "ts.cumret", "ts", A::Time, P_TS_CUMRET, R::F64, PIT_SERIES, "cumret()"),
    alias!("ewm", "ts.ewm", "ts", A::Time, P_TS_EWM, R::F64, PIT_SERIES, "ewm(px.return, 10)"),
    alias!("rolling_mean", "ts.avg", "ts", A::Time, P_ROLLING_N, R::F64, PIT_WIN, "rolling_mean(px.close, 20)"),
    alias!("rolling_std", "ts.std", "ts", A::Time, P_ROLLING_N, R::F64, PIT_WIN, "rolling_std(px.return, 63)"),
    alias!("rolling_sum", "ts.sum", "ts", A::Time, P_ROLLING_N, R::F64, PIT_WIN, "rolling_sum(px.volume, 5)"),
    alias!("rolling_min", "ts.min", "ts", A::Time, P_ROLLING_N, R::F64, PIT_WIN, "rolling_min(px.low, 20)"),
    alias!("rolling_max", "ts.max", "ts", A::Time, P_ROLLING_N, R::F64, PIT_WIN, "rolling_max(px.high, 20)"),
    alias!("rank", "xs.rank", "xs", A::CrossSection, P_XS, R::F64, PIT_XS, "rank(val.pe)"),
    alias!("pct_rank", "xs.pct_rank", "xs", A::CrossSection, P_XS, R::F64, PIT_XS, "pct_rank(val.pe)"),
    alias!("zscore", "xs.zscore", "xs", A::CrossSection, P_XS, R::F64, PIT_XS, "zscore(qual.roe, by = ref.sector)"),
    alias!("demean", "xs.demean", "xs", A::CrossSection, P_XS, R::F64, PIT_XS, "demean(px.return)"),
    alias!("winsorize", "xs.winsorize", "xs", A::CrossSection, P_XS_WINS, R::F64, PIT_XS, "winsorize(val.pe, 0.05)"),
    alias!("bucket", "xs.bucket", "xs", A::CrossSection, P_XS_BUCKET, R::I64, PIT_XS, "bucket(mkt.market_cap, 5)"),
    alias!("neutralize", "xs.neutralize", "xs", A::CrossSection, P_XS_NEUT, R::F64, PIT_XS, "neutralize(px.return, by = ref.sector)"),
    // ---- universes -----------------------------------------------------------------------
    uni!("ids", P_U_IDS, &[], "Explicit instruments; LEI/ODI literals expand to the entity's instruments valid at d (needs entity_map).",
        "explicit list; LEI/ODI expansion uses entity_map valid at d and known by the cut-off",
        "universe ids(\"FIGI:BBG00SQA0A04\", \"FIGI:BBG00SQA0B02\") | select c = px.close | as_of 2026-12-04T21:00:00Z adjust raw"),
    uni!("members", P_U_MEMBERS, &[DatasetId::IndexMembershipPit], "Index members valid at d (survivorship-bias-free).",
        "membership rows valid at d and known by the cut-off; latest knowledge per interval",
        "universe members(\"IDX:IBOV\") | select c = px.close | as_of 2026-12-04T21:00:00Z adjust raw"),
    uni!("watchlist", P_U_NAME, &[], "Members of a desktop watchlist (host-provided input table).",
        "user list materialised by the host; carries no revision history",
        "universe watchlist(\"core\") | select c = px.close | as_of 2026-12-04T21:00:00Z adjust raw"),
    uni!("saved", P_U_NAME, &[], "A saved universe (`universes/<name>.sqq` of the active project).",
        "the saved universe expression is evaluated with this query's cut-offs",
        "universe saved(\"br_large\") | select c = px.close | as_of 2026-12-04T21:00:00Z adjust raw"),
    uni!("screen", P_U_SCREEN, &[], "Members of base for which pred is true at d; xs.* in pred range over base.",
        "pred evaluated at d with the cut-off of d over base's members at d",
        "universe screen(members(\"IDX:IBOV\"), mkt.market_cap > 1bn) | select c = px.close | as_of 2026-12-04T21:00:00Z adjust raw"),
    FunctionDef {
        name: "holdings",
        namespace: "universe",
        axis: A::Universe,
        params: P_U_HOLDINGS,
        returns: R::Universe,
        alias_of: None,
        datasets: &[DatasetId::HoldingsPit, DatasetId::Portfolios],
        pit: "ODI: disclosure with max report_date <= (at ?? d) among rows known by the cut-off; PORT: positions with effective_date <= (at ?? d), unversioned",
        doc: "Positions of a fund/entity disclosure (`ODI:`, holdings_pit) or of a project portfolio (`PORT:`, portfolios); carries member.weight, member.quantity, member.market_value.",
        examples: &[ex(
            "universe holdings(\"ODI:fund-sq-0001\") | select w = member.weight | as_of 2026-12-04T21:00:00Z",
            "complete query",
        )],
    },
    FunctionDef {
        name: "portfolio",
        namespace: "universe",
        axis: A::Universe,
        params: P_U_NAME,
        returns: R::Universe,
        alias_of: Some("holdings"),
        datasets: &[DatasetId::Portfolios],
        pit: "positions with effective_date <= d; rows flagged unversioned_user_data",
        doc: "Positions of a project portfolio; canonicalised to holdings(\"PORT:<name>\").",
        examples: &[ex(
            "universe portfolio(\"core_br\") | select q = member.quantity | as_of 2026-12-04T21:00:00Z",
            "complete query",
        )],
    },
    FunctionDef {
        name: "peers",
        namespace: "universe",
        axis: A::Universe,
        params: P_U_PEERS,
        returns: R::Universe,
        alias_of: None,
        datasets: &[DatasetId::EntityMap, DatasetId::Peers],
        pit: "anchor attributes and candidate rows valid at d, known by the cut-off",
        doc: "Peers of an anchor: same sector and asset class (`sector`, entity_map) or a curated list (`curated:<id>`, peers; carries member.rank).",
        examples: &[ex(
            "universe peers(\"FIGI:BBG00SQA0A04\") | select c = px.close | as_of 2026-12-04T21:00:00Z adjust raw",
            "complete query",
        )],
    },
    uni!("all", P_U_ALL, DS_EM, "Every instrument valid at d whose attributes match all kwargs.",
        "entity_map rows valid at d, known by the cut-off",
        "universe all(country = \"BR\", asset_class = \"equity\") | select c = px.close | as_of 2026-12-04T21:00:00Z adjust raw"),
    uni!("listing", P_U_LISTING, DS_EM, "Instruments of the same issuer listed on a MIC.",
        "entity_map rows valid at d, known by the cut-off",
        "universe listing(members(\"IDX:IBOV\"), mic = \"BVMF\") | select c = px.close | as_of 2026-12-04T21:00:00Z adjust raw"),
    FunctionDef {
        name: "primary",
        namespace: "universe",
        axis: A::Universe,
        params: P_U_PRIMARY,
        returns: R::Universe,
        alias_of: None,
        datasets: &[DatasetId::EntityMap, DatasetId::RawOhlcv],
        pit: "entity_map valid at d known by the cut-off; turnover from bars known by the cut-off",
        doc: "Per issuer, the member with the highest median turnover over the 63 weekdays ending d (ties: FIGI ascending).",
        examples: &[ex(
            "universe primary(members(\"IDX:IBOV\")) | select c = px.close | as_of 2026-12-04T21:00:00Z adjust raw",
            "complete query",
        )],
    },
    // ---- stages --------------------------------------------------------------------------
    stage!("universe", "Universe expression evaluated per evaluation date.",
        "universe members(\"IDX:IBOV\") | select c = px.close | as_of 2026-12-04T21:00:00Z adjust raw"),
    stage!("let", "Inlined (macro) binding usable in screen, where, select, group by, order and other lets.",
        "universe members(\"IDX:IBOV\") | let z = xs.zscore(qual.roe) | select z | as_of 2026-12-04T21:00:00Z"),
    stage!("where", "Row filter after the universe (repeatable; AND-combined).",
        "universe members(\"IDX:IBOV\") | where val.pe between 0 and 30 | select pe = val.pe | as_of 2026-12-04T21:00:00Z adjust raw"),
    stage!("select", "Output items (repeatable; concatenated).",
        "universe members(\"IDX:IBOV\") | select c = px.close, v = px.volume | as_of 2026-12-04T21:00:00Z adjust raw"),
    stage!("group by", "One row per distinct key tuple per date; items must be xs.* aggregates, constants or keys.",
        "universe members(\"IDX:IBOV\") | group by ref.sector | select n = xs.count(px.close) | as_of 2026-12-04T21:00:00Z adjust raw"),
    stage!("dates", "Evaluation calendar (weekday based) with optional freq and fill.",
        "universe members(\"IDX:IBOV\") | select c = px.close | dates -1Y..0D freq M | as_of 2026-12-04T21:00:00Z adjust raw"),
    stage!("as_of", "Mandatory knowledge instant, PIT mode, adjustment and output currency.",
        "universe members(\"IDX:IBOV\") | select c = px.close | as_of 2026-12-04T21:00:00Z pit fixed adjust split_adjusted"),
    stage!("order", "Ordering per evaluation date.",
        "universe members(\"IDX:IBOV\") | select pe = val.pe | order pe desc | as_of 2026-12-04T21:00:00Z adjust raw"),
    stage!("limit", "Row limit per evaluation date.",
        "universe members(\"IDX:IBOV\") | select pe = val.pe | order pe | limit 10 | as_of 2026-12-04T21:00:00Z adjust raw"),
    stage!("shape", "Long (default) or wide output.",
        "universe members(\"IDX:IBOV\") | select c = px.close | shape wide | as_of 2026-12-04T21:00:00Z adjust raw"),
    stage!("options", "Presentation options.",
        "universe members(\"IDX:IBOV\") | select c = px.close | options nulls = drop_any | as_of 2026-12-04T21:00:00Z adjust raw"),
    // ---- options -------------------------------------------------------------------------
    option!("options.nulls", "keep | drop_empty_rows | drop_any.",
        "universe members(\"IDX:IBOV\") | select c = px.close | options nulls = drop_empty_rows | as_of 2026-12-04T21:00:00Z adjust raw"),
    option!("options.sort", "date_id | id_date (id_date conflicts with an order stage).",
        "universe members(\"IDX:IBOV\") | select c = px.close | options sort = id_date | as_of 2026-12-04T21:00:00Z adjust raw"),
    option!("options.date_format", "date | timestamp (eval_ts(d)).",
        "universe members(\"IDX:IBOV\") | select c = px.close | options date_format = timestamp | as_of 2026-12-04T21:00:00Z adjust raw"),
    option!("options.scale", "none | k | m | bn | tn for bare currency/shares fields.",
        "universe members(\"IDX:IBOV\") | select cap = mkt.market_cap | options scale = bn | as_of 2026-12-04T21:00:00Z adjust raw"),
    option!("options.addcols", "none | meta: adds every legal accessor of each bare field item.",
        "universe members(\"IDX:IBOV\") | select c = px.close | options addcols = meta | as_of 2026-12-04T21:00:00Z adjust raw"),
    // ---- metadata accessors --------------------------------------------------------------
    meta!(".date", R::Date, "Observation date of the supplying row.", "px.close.date"),
    meta!(".known_at", R::Timestamp, "known_at of the supplying row (Timestamp ns UTC).", "px.close.known_at"),
    meta!(".period_end", R::Date, "Fiscal period end of the supplying row.", "fa.revenue.period_end"),
    meta!(".vintage_id", R::Utf8, "Vintage id of the supplying row.", "fa.eps_diluted(period = FY).vintage_id"),
    meta!(".currency", R::Utf8, "Currency of the supplying row.", "fa.revenue.currency"),
];

/// Reducers accepted by `rolling(x, w, R)`.
pub const ROLLING_REDUCERS: &[&str] = &[
    "avg", "sum", "min", "max", "median", "std", "var", "skew", "kurt", "first", "last", "count",
    "product", "cagr",
];

/// `rolling_*(x, n)` aliases whose `n` becomes `nB`.
#[must_use]
pub fn rolling_alias(name: &str) -> Option<&'static str> {
    match name {
        "rolling_mean" => Some("ts.avg"),
        "rolling_std" => Some("ts.std"),
        "rolling_sum" => Some("ts.sum"),
        "rolling_min" => Some("ts.min"),
        "rolling_max" => Some("ts.max"),
        _ => None,
    }
}

/// Every registry entry (unsorted declaration order).
#[must_use]
pub fn functions() -> &'static [FunctionDef] {
    FUNCTIONS
}

/// Looks up an entry by name.
#[must_use]
pub fn function(name: &str) -> Option<&'static FunctionDef> {
    FUNCTIONS.iter().find(|f| f.name == name)
}

#[derive(Serialize)]
struct JsonParam<'a> {
    name: &'a str,
    #[serde(rename = "type")]
    ty: FnParamType,
    required: bool,
    default: Option<&'a str>,
    doc: &'a str,
}

#[derive(Serialize)]
struct JsonExample<'a> {
    sqq: &'a str,
    doc: &'a str,
}

#[derive(Serialize)]
struct JsonEntry<'a> {
    name: &'a str,
    namespace: &'a str,
    axis: Axis,
    params: Vec<JsonParam<'a>>,
    returns: String,
    alias_of: Option<&'a str>,
    aliases: Vec<&'a str>,
    datasets: Vec<&'a str>,
    pit: &'a str,
    doc: &'a str,
    examples: Vec<JsonExample<'a>>,
}

#[derive(Serialize)]
struct JsonRegistry<'a> {
    version: &'a str,
    catalog_version: &'a str,
    entries: Vec<JsonEntry<'a>>,
}

fn build_json() -> String {
    let mut entries: Vec<JsonEntry<'_>> = FUNCTIONS
        .iter()
        .map(|f| {
            let mut aliases: Vec<&str> = FUNCTIONS
                .iter()
                .filter(|a| a.alias_of == Some(f.name))
                .map(|a| a.name)
                .collect();
            aliases.sort_unstable();
            JsonEntry {
                name: f.name,
                namespace: f.namespace,
                axis: f.axis,
                params: f
                    .params
                    .iter()
                    .map(|p| JsonParam {
                        name: p.name,
                        ty: p.ty,
                        required: p.required,
                        default: p.default,
                        doc: p.doc,
                    })
                    .collect(),
                returns: f.returns.json(),
                alias_of: f.alias_of,
                aliases,
                datasets: f.datasets.iter().map(|d| d.name()).collect(),
                pit: f.pit,
                doc: f.doc,
                examples: f
                    .examples
                    .iter()
                    .map(|e| JsonExample {
                        sqq: e.sqq,
                        doc: e.doc,
                    })
                    .collect(),
            }
        })
        .collect();
    entries.sort_by(|a, b| a.name.cmp(b.name));
    let doc = JsonRegistry {
        version: FUNCTIONS_VERSION,
        catalog_version: CATALOG_VERSION,
        entries,
    };
    serde_json::to_string_pretty(&doc).unwrap_or_default()
}

/// The `squant.functions.v1` JSON document (built once, deterministic).
#[must_use]
pub fn functions_registry_json() -> &'static str {
    static JSON: OnceLock<String> = OnceLock::new();
    JSON.get_or_init(build_json)
}
