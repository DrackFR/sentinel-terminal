//! Field catalog `squant.fields.v1` (SPEC-0015 §4.5.1), loaded once from the embedded
//! `fields.toml`.

use std::sync::OnceLock;

use serde::{Deserialize, Serialize};

use super::datasets::DatasetId;
use crate::query::ast::MetaKind;

/// Catalog version (part of `query_hash`).
pub const CATALOG_VERSION: &str = "squant.fields.v1";

const FIELDS_TOML: &str = include_str!("fields.toml");

/// Value type of a field.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ValueType {
    /// 64-bit float.
    F64,
    /// 64-bit integer.
    I64,
    /// Boolean.
    Bool,
    /// UTF-8 text.
    Utf8,
    /// Calendar date.
    Date,
}

/// Point-in-time semantics of a field.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PitSemantics {
    /// Immutable market event known at `known_at_ns`.
    MarketEvent,
    /// Revisable value with vintages.
    Bitemporal,
    /// Reference data with validity intervals.
    Reference,
    /// Derived from other fields.
    Derived,
}

/// Period model (A1).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PeriodModel {
    /// No fiscal period.
    #[default]
    None,
    /// Reported actuals.
    Actual,
    /// Estimates.
    Estimate,
}

/// Planner leaf implementation of a field.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FieldKind {
    /// OHLCV column.
    Px,
    /// Close-to-close return.
    PxReturn,
    /// Raw close times raw volume.
    Turnover,
    /// Dividend/JCP cash.
    CaCash,
    /// Share-ratio events.
    CaSplit,
    /// Macro series.
    Macro,
    /// Fundamentals.
    Fund,
    /// Estimates (period metrics).
    Est,
    /// Estimates (horizon metrics).
    EstHorizon,
    /// Entity reference attribute.
    Ref,
    /// FX close.
    Fx,
    /// Extracted KPI.
    Kpi,
    /// Universe-carried attribute.
    Member,
    /// SQQ derivation.
    Derived,
}

/// Parameter value kinds.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ParamType {
    /// One of the listed words.
    Enum(&'static [&'static str]),
    /// Integer or integer range.
    OffsetRange,
    /// Fiscal label or fiscal range.
    FiscalRange,
    /// `"fiscal"` or `"MM-DD"`.
    YearEnd,
    /// Boolean.
    Bool,
    /// String.
    Str,
    /// Date range or single date bound.
    DateRange,
    /// `D W M Q Y`.
    Freq,
    /// `none | prev | prev(n)`.
    Fill,
    /// ISO currency string.
    Currency,
}

/// A field parameter.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct ParamDef {
    /// Name.
    pub name: &'static str,
    /// Value kind.
    pub ty: ParamType,
    /// Default (SQQ spelling), if any.
    pub default: Option<&'static str>,
    /// Positional index for call-style fields (`macro`, `kpi`, `fx.close`), if positional.
    pub positional: Option<usize>,
    /// Required.
    pub required: bool,
    /// Documentation.
    pub doc: &'static str,
}

const fn p(
    name: &'static str,
    ty: ParamType,
    default: Option<&'static str>,
    doc: &'static str,
) -> ParamDef {
    ParamDef {
        name,
        ty,
        default,
        positional: None,
        required: false,
        doc,
    }
}

const fn pos(name: &'static str, ty: ParamType, idx: usize, doc: &'static str) -> ParamDef {
    ParamDef {
        name,
        ty,
        default: None,
        positional: Some(idx),
        required: true,
        doc,
    }
}

/// Parameters accepted by every field (§4.5.1 A1).
pub const COMMON_PARAMS: &[ParamDef] = &[
    p(
        "dates",
        ParamType::DateRange,
        None,
        "the item's own evaluation dates (range or single bound)",
    ),
    p(
        "freq",
        ParamType::Freq,
        None,
        "the item's own calendar frequency inside its dates",
    ),
    p(
        "fill",
        ParamType::Fill,
        Some("none"),
        "carry the last non-null value forward (`prev` = `prev(260)`)",
    ),
    p(
        "currency",
        ParamType::Currency,
        None,
        "convert with `fx.close` at the value's date (monetary units only)",
    ),
    p(
        "scale",
        ParamType::Enum(&["k", "m", "bn", "tn"]),
        None,
        "divide by 1e3/1e6/1e9/1e12 (currency/shares units only)",
    ),
];

const ACTUAL_PARAMS: &[ParamDef] = &[
    p(
        "period",
        ParamType::Enum(&["FY", "FQ", "LTM"]),
        Some("LTM"),
        "fiscal period kind",
    ),
    p(
        "offset",
        ParamType::OffsetRange,
        Some("0"),
        "0 = latest period known at d, negative = earlier; or a range",
    ),
    p(
        "fiscal",
        ParamType::FiscalRange,
        None,
        "absolute fiscal period (`FY2022`, `2023Q3`) or range",
    ),
    p(
        "year_end",
        ParamType::YearEnd,
        Some("\"fiscal\""),
        "calendarisation year end (`\"MM-DD\"`)",
    ),
];

const ESTIMATE_PARAMS: &[ParamDef] = &[
    p(
        "stat",
        ParamType::Enum(&["mean", "median", "high", "low", "count", "std"]),
        Some("mean"),
        "snapshot statistic",
    ),
    p(
        "source",
        ParamType::Enum(&["consensus", "guidance"]),
        Some("consensus"),
        "estimate source",
    ),
    p(
        "period",
        ParamType::Enum(&["FY", "FQ", "BF1", "BF2"]),
        Some("FY"),
        "period kind (`NTM` = `BF1`)",
    ),
    p(
        "offset",
        ParamType::OffsetRange,
        Some("1"),
        "forward index (1..5 for FY, 1..8 for FQ) or range",
    ),
    p(
        "fiscal",
        ParamType::FiscalRange,
        None,
        "absolute fiscal period or range",
    ),
];

const HORIZON_PARAMS: &[ParamDef] = &[
    p(
        "stat",
        ParamType::Enum(&["mean", "median", "high", "low", "count", "std"]),
        Some("mean"),
        "snapshot statistic",
    ),
    p(
        "source",
        ParamType::Enum(&["consensus"]),
        Some("consensus"),
        "estimate source (consensus only)",
    ),
];

const MACRO_PARAMS: &[ParamDef] = &[
    pos("series_id", ParamType::Str, 0, "canonical macro series id"),
    p(
        "include_preliminary",
        ParamType::Bool,
        Some("false"),
        "include preliminary releases",
    ),
];

const KPI_PARAMS: &[ParamDef] = &[
    pos("metric", ParamType::Str, 0, "KPI metric name"),
    p(
        "review",
        ParamType::Str,
        Some("\"human_verified\""),
        "`\"human_verified\"` (default) or `\"any\"`",
    ),
];

const FX_PARAMS: &[ParamDef] = &[pos(
    "pair",
    ParamType::Str,
    0,
    "six-letter pair, base then quote (e.g. `\"USDBRL\"`)",
)];

/// A catalog field.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct FieldDef {
    /// Namespaced id (`px.close`).
    pub id: String,
    /// Planner leaf kind.
    pub kind: FieldKind,
    /// Source column / metric.
    pub column: Option<String>,
    /// Dataset (None for derived and universe-carried fields).
    pub dataset: Option<DatasetId>,
    /// Value type.
    pub value_type: ValueType,
    /// Unit (`price`, `shares`, `currency`, `currency_per_share`, `ratio`, ...).
    pub unit: String,
    /// PIT semantics.
    pub pit: PitSemantics,
    /// Requires an explicit adjustment mode.
    pub adjustment_sensitive: bool,
    /// Field-specific parameters.
    pub params: &'static [ParamDef],
    /// Legal metadata accessors.
    pub meta: Vec<MetaKind>,
    /// Period model.
    pub period_model: PeriodModel,
    /// Flow (sum of quarters) vs stock metric — fundamentals only.
    pub flow: bool,
    /// SQQ derivation for derived fields.
    pub derivation: Option<String>,
    /// Documentation.
    pub doc: String,
}

impl FieldDef {
    /// Whether the unit is monetary (per-field `currency` allowed).
    #[must_use]
    pub fn is_monetary(&self) -> bool {
        matches!(
            self.unit.as_str(),
            "currency" | "currency_per_share" | "price"
        )
    }

    /// Whether per-field `scale` is allowed.
    #[must_use]
    pub fn is_scalable(&self) -> bool {
        matches!(self.unit.as_str(), "currency" | "shares")
    }

    /// Whether the field is called with positional arguments (`macro`, `kpi`, `fx.close`).
    #[must_use]
    pub fn is_call_style(&self) -> bool {
        self.params.iter().any(|p| p.positional.is_some())
    }

    /// Looks up a field-specific parameter.
    #[must_use]
    pub fn param(&self, name: &str) -> Option<&'static ParamDef> {
        self.params.iter().find(|p| p.name == name)
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawCatalog {
    version: String,
    field: Vec<RawField>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawField {
    id: String,
    kind: FieldKind,
    column: Option<String>,
    dataset: Option<DatasetId>,
    value_type: ValueType,
    unit: String,
    pit: PitSemantics,
    #[serde(default)]
    adjustment_sensitive: bool,
    #[serde(default)]
    param_set: Option<String>,
    #[serde(default)]
    meta: Vec<MetaKind>,
    #[serde(default)]
    period_model: PeriodModel,
    #[serde(default)]
    flow: bool,
    derivation: Option<String>,
    doc: String,
}

fn param_set(name: Option<&str>) -> Result<&'static [ParamDef], String> {
    Ok(match name {
        None | Some("none") => &[],
        Some("macro") => MACRO_PARAMS,
        Some("kpi") => KPI_PARAMS,
        Some("fx") => FX_PARAMS,
        Some("actual") => ACTUAL_PARAMS,
        Some("estimate") => ESTIMATE_PARAMS,
        Some("horizon") => HORIZON_PARAMS,
        Some(other) => return Err(format!("unknown param_set `{other}`")),
    })
}

fn load() -> Result<Vec<FieldDef>, String> {
    let raw: RawCatalog = toml::from_str(FIELDS_TOML).map_err(|e| e.to_string())?;
    if raw.version != CATALOG_VERSION {
        return Err("catalog version mismatch".to_owned());
    }
    let mut out = Vec::with_capacity(raw.field.len());
    for f in raw.field {
        out.push(FieldDef {
            params: param_set(f.param_set.as_deref())?,
            id: f.id,
            kind: f.kind,
            column: f.column,
            dataset: f.dataset,
            value_type: f.value_type,
            unit: f.unit,
            pit: f.pit,
            adjustment_sensitive: f.adjustment_sensitive,
            meta: f.meta,
            period_model: f.period_model,
            flow: f.flow,
            derivation: f.derivation,
            doc: f.doc,
        });
    }
    out.sort_by(|a, b| a.id.cmp(&b.id));
    Ok(out)
}

fn catalog() -> &'static Result<Vec<FieldDef>, String> {
    static CATALOG: OnceLock<Result<Vec<FieldDef>, String>> = OnceLock::new();
    CATALOG.get_or_init(load)
}

/// Every field, sorted by id (empty if the embedded catalog failed to load; see
/// [`catalog_error`]).
#[must_use]
pub fn fields() -> &'static [FieldDef] {
    match catalog() {
        Ok(v) => v,
        Err(_) => &[],
    }
}

/// Load error of the embedded catalog, if any.
#[must_use]
pub fn catalog_error() -> Option<&'static str> {
    catalog().as_ref().err().map(String::as_str)
}

/// Looks up a field by id.
#[must_use]
pub fn field(id: &str) -> Option<&'static FieldDef> {
    let f = fields();
    f.binary_search_by(|x| x.id.as_str().cmp(id))
        .ok()
        .and_then(|i| f.get(i))
}

/// Whether some field id starts with `prefix.`.
#[must_use]
pub fn field_prefix_exists(prefix: &str) -> bool {
    fields().iter().any(|f| {
        f.id.len() > prefix.len()
            && f.id.starts_with(prefix)
            && f.id.as_bytes()[prefix.len()] == b'.'
    })
}

/// Text search over ids and docs (`sq.fields.search`).
#[must_use]
pub fn search(text: &str) -> Vec<&'static FieldDef> {
    let needle = text.to_lowercase();
    fields()
        .iter()
        .filter(|f| f.id.contains(&needle) || f.doc.to_lowercase().contains(&needle))
        .collect()
}

/// Catalog as JSON (`catalog.fields` op, `sq.fields.describe`).
#[must_use]
pub fn fields_catalog_json() -> &'static str {
    static JSON: OnceLock<String> = OnceLock::new();
    JSON.get_or_init(|| {
        let doc = serde_json::json!({
            "version": CATALOG_VERSION,
            "common_params": COMMON_PARAMS,
            "fields": fields(),
        });
        serde_json::to_string(&doc).unwrap_or_default()
    })
}

/// Reserved namespaces that contain no entries (§3, §4.5.1).
pub const RESERVED_NAMESPACES: &[&str] = &["ta", "user", "seg", "own", "esg", "rating"];
