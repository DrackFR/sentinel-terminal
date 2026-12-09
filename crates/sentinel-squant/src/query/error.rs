//! Stable, span-carrying SQQ compile errors (SPEC-0015 §4.6.12).
//!
//! Every error has a stable code (`E1xx` syntax, `E2xx` type, `E3xx` point-in-time,
//! `E4xx` dataset/resource), a byte span into the query text, a message and an optional
//! hint. Messages and hints never echo literal values from the query (Rule S5); they may
//! name catalog fields, registry functions and SQQ keywords.

use std::fmt;

use serde::{Deserialize, Serialize};

use crate::catalog::DatasetId;

/// Half-open byte range `[start, end)` into the SQQ text. `0..0` when the AST did not
/// come from text (e.g. canonical JSON).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Hash, Serialize, Deserialize)]
pub struct Span {
    /// First byte of the offending token(s).
    pub start: u32,
    /// One past the last byte.
    pub end: u32,
}

impl Span {
    /// Builds a span from byte offsets (saturating at `u32::MAX`; texts are ≤ 16 KiB).
    #[must_use]
    pub fn new(start: usize, end: usize) -> Self {
        Self {
            start: u32::try_from(start).unwrap_or(u32::MAX),
            end: u32::try_from(end).unwrap_or(u32::MAX),
        }
    }

    /// Smallest span covering both.
    #[must_use]
    pub fn join(self, other: Self) -> Self {
        if self == Self::default() {
            return other;
        }
        if other == Self::default() {
            return self;
        }
        Self {
            start: self.start.min(other.start),
            end: self.end.max(other.end),
        }
    }
}

macro_rules! error_codes {
    ($( $variant:ident = $code:literal, $doc:literal; )*) => {
        /// Stable error variants. Codes are never reused or renumbered.
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
        pub enum ErrorCode {
            $( #[doc = $doc] $variant, )*
        }

        impl ErrorCode {
            /// Every code, in declaration order.
            pub const ALL: &'static [ErrorCode] = &[ $( ErrorCode::$variant, )* ];

            /// Stable `Ennn` code.
            #[must_use]
            pub const fn code(self) -> &'static str {
                match self { $( ErrorCode::$variant => $code, )* }
            }

            /// Variant name (e.g. `DatasetUnavailable`).
            #[must_use]
            pub const fn name(self) -> &'static str {
                match self { $( ErrorCode::$variant => stringify!($variant), )* }
            }

            /// One-line description of the trigger.
            #[must_use]
            pub const fn doc(self) -> &'static str {
                match self { $( ErrorCode::$variant => $doc, )* }
            }
        }
    };
}

error_codes! {
    // E100–E119: syntax (pre-A1 range).
    UnexpectedToken = "E100", "a token that the grammar does not allow at this position";
    UnexpectedEnd = "E101", "the query ended where more input was required";
    InvalidCharacter = "E102", "a character that starts no SQQ token";
    UnterminatedString = "E103", "a string literal without its closing quote or with a bad escape";
    QueryTextTooLong = "E104", "query text larger than 16 KiB";
    InvalidTimestamp = "E105", "malformed RFC 3339 timestamp, or a date where a timestamp is required";
    InvalidDate = "E106", "malformed or impossible calendar date";
    MissingUniverse = "E107", "the query has no `universe` stage";
    MissingSelect = "E108", "the query has no `select` item";
    InvalidInteger = "E109", "an integer that is negative, fractional or out of range where a count is required (incl. the bounds of §4.6.12)";
    // E120–E139: syntax (A1 range).
    DuplicateStage = "E120", "a single-occurrence stage repeated";
    InvalidDuration = "E121", "zero/oversized duration, or a unit not allowed here";
    InvalidNumericLiteral = "E122", "unknown magnitude suffix, or `nan`";
    InvalidFiscalLiteral = "E123", "fiscal literal with an invalid quarter or year";
    InvalidRange = "E124", "mixed range bound kinds, a range kind not allowed here, or lo > hi";
    DuplicateParameter = "E125", "the same parameter, option or name given twice";
    InvalidOption = "E126", "unknown `options` key or value";
    DateOutOfRange = "E127", "a date, timestamp, resolved bound, calendar date or eval_ts not representable as i64 nanoseconds since the epoch";
    // E200–E219: type (pre-A1 range).
    TypeMismatch = "E200", "operand or argument of the wrong type";
    NonCanonicalIdentifier = "E201", "identifier literal without a canonical prefix (bare ticker)";
    InvalidIdentifier = "E202", "canonical identifier literal whose body fails validation";
    ArityMismatch = "E203", "wrong number of positional arguments";
    NotAField = "E204", "parameters or a call applied to something that is not a field or function";
    // E220–E259: type (A1 range).
    AmbiguousReductionAxis = "E220", "bare aggregate whose reduction axis is ambiguous";
    UnknownFunction = "E221", "name absent from the field catalog and the function registry";
    UnknownParameter = "E222", "parameter not declared for the field or function";
    ParameterTypeMismatch = "E223", "parameter value of the wrong kind";
    NonAggregateInGroup = "E224", "non-aggregate item under `group by`";
    InvalidGroupKey = "E225", "group key of type F64 or Timestamp";
    GroupShapeUnsupported = "E226", "`group by` with `shape wide`";
    MultiPeriodRequiresLong = "E227", "period range with `shape wide`";
    IncompatiblePeriodSets = "E228", "two multi-period items with different period specs";
    PeriodRequiresEstimates = "E229", "`NTM`/`BF1`/`BF2` on an actuals field";
    ConflictingPeriodParams = "E230", "`offset` and `fiscal` given together";
    MetaNotApplicable = "E231", "metadata accessor on an expression or a field lacking it";
    MemberAttributeUnavailable = "E232", "`member.*` without a single carrying universe, or inside `of`";
    LetCycle = "E233", "cyclic `let` bindings";
    InvalidWindow = "E234", "window on a cumulative/series transform, or `all` where not allowed";
    LookupRequiresInstrument = "E235", "`of` id is not a `FIGI:` literal";
    InListTypeMismatch = "E236", "mixed or mismatched `in` literal types";
    ScaleNotApplicable = "E237", "`scale` on a unit other than currency/shares";
    CrossSectionInsideLookup = "E238", "`xs.*` inside `of`";
    SortConflictsWithOrder = "E239", "`sort = id_date` together with an `order` stage";
    InvalidHolderId = "E240", "`holdings` literal is not `ODI:` or `PORT:`";
    ByInsideGroup = "E241", "`by=` on an aggregate under `group by`";
    BlendedStatUnsupported = "E242", "blended period with a `stat` other than mean/median";
    CurrencyNotApplicable = "E243", "per-field `currency` on a non-monetary field";
    MultiPeriodNotAllowedHere = "E244", "period range inside a function argument";
    ConflictingItemCalendars = "E245", "one select item mixes fields with different per-field `dates`/`freq`";
    // E300–E319: point-in-time (pre-A1 range; E301–E303 fixed by §4.7).
    MissingAsOf = "E301", "no `as_of` stage and no `as_of=` argument";
    ConflictingAsOf = "E302", "`as_of` stage and `as_of=` argument disagree";
    MissingAdjustment = "E303", "adjustment-sensitive field without an explicit adjustment mode";
    FieldNotPointInTimeSafe = "E304", "field whose dataset carries no `known_at` column";
    AsOfAboveCeiling = "E305", "`as_of` later than the job's `as_of_ceiling`";
    // E320–E339: point-in-time (A1 range).
    RelativeDateAfterAsOf = "E320", "a relative bound resolves after the `as_of` date";
    WallClockForbidden = "E321", "`today` / `now` (the wall clock is never an anchor)";
    ForwardOffsetOnActuals = "E322", "`offset > 0` on an actuals field";
    DateAfterAsOf = "E323", "absolute per-field `dates` bound or `holdings(at=)` after the `as_of` date";
    // E400–E419: dataset / resource (pre-A1 range).
    QueryTooLarge = "E400", "a compile-time size limit is exceeded (incl. parser depth)";
    DatasetUnavailable = "E401", "a needed optional dataset is absent from the store";
    CurrencyConversionUnavailable = "E402", "currency conversion needs `entity_map` FX instruments";
    SavedUniverseUnavailable = "E403", "`saved(...)` names a universe the host did not provide";
    CatalogUnavailable = "E404", "the embedded field catalog failed to load";
    InvalidAst = "E405", "canonical AST JSON that does not match `squant.query.ast.v1`";
    // E420–E439: dataset / resource (A1 range).
    UniverseTooLarge = "E420", "more than 20,000 members at an evaluation date (run time)";
    AstInputTooLarge = "E421", "canonical AST JSON larger than 256 KiB, nested deeper than D_max (262), or with more than 200,000 JSON values";
}

/// A compile error with stable code, byte span, message and optional hint.
#[derive(Debug, Clone, PartialEq, thiserror::Error)]
pub struct QueryError {
    /// Stable variant / code.
    pub code: ErrorCode,
    /// Offending byte range of the SQQ text.
    pub span: Span,
    /// Human/AI readable description (no literal values).
    pub message: String,
    /// Optional actionable hint (≤ 512 bytes, no literal values).
    pub hint: Option<String>,
    /// Dataset named by `DatasetUnavailable` (and dataset-related errors).
    pub dataset: Option<DatasetId>,
    /// Catalog field named by `FieldNotPointInTimeSafe`.
    pub field: Option<String>,
}

/// Maximum hint length in bytes (§4.6.12).
pub const MAX_HINT_BYTES: usize = 512;

impl QueryError {
    /// New error without hint.
    #[must_use]
    pub fn new(code: ErrorCode, span: Span, message: impl Into<String>) -> Self {
        Self {
            code,
            span,
            message: message.into(),
            hint: None,
            dataset: None,
            field: None,
        }
    }

    /// Attaches a hint, truncated on a char boundary to [`MAX_HINT_BYTES`].
    #[must_use]
    pub fn with_hint(mut self, hint: impl Into<String>) -> Self {
        let mut hint: String = hint.into();
        if hint.len() > MAX_HINT_BYTES {
            let mut cut = MAX_HINT_BYTES;
            while !hint.is_char_boundary(cut) {
                cut -= 1;
            }
            hint.truncate(cut);
        }
        self.hint = Some(hint);
        self
    }

    /// `DatasetUnavailable { dataset }`.
    #[must_use]
    pub fn dataset_unavailable(dataset: DatasetId, span: Span) -> Self {
        let mut e = Self::new(
            ErrorCode::DatasetUnavailable,
            span,
            format!("dataset `{}` is not present in this store", dataset.name()),
        )
        .with_hint("this construct needs an optional dataset that has no data yet; remove it or ingest the dataset");
        e.dataset = Some(dataset);
        e
    }

    /// `FieldNotPointInTimeSafe { field }`.
    #[must_use]
    pub fn not_pit_safe(field: &str, span: Span) -> Self {
        let mut e = Self::new(
            ErrorCode::FieldNotPointInTimeSafe,
            span,
            format!("field `{field}` has no `known_at` column in this store and cannot be read point-in-time"),
        );
        e.field = Some(field.to_owned());
        e
    }

    /// `QueryTooLarge` with the standard rewrite hint.
    #[must_use]
    pub fn too_large(what: &str, span: Span) -> Self {
        Self::new(
            ErrorCode::QueryTooLarge,
            span,
            format!("query too large: {what}"),
        )
        .with_hint(
            "add `group by`, a `limit`, a narrower `screen(...)`, or a shorter `dates` range",
        )
    }

    /// Stable `Ennn` code.
    #[must_use]
    pub fn code_str(&self) -> &'static str {
        self.code.code()
    }
}

impl fmt::Display for QueryError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "{} {} at {}..{}: {}",
            self.code.code(),
            self.code.name(),
            self.span.start,
            self.span.end,
            self.message
        )?;
        if let Some(hint) = &self.hint {
            write!(f, " (hint: {hint})")?;
        }
        Ok(())
    }
}

/// Convenience alias.
pub type QResult<T> = Result<T, QueryError>;
