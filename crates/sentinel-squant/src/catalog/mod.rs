//! SQuant field catalog, function registry and dataset contract (SPEC-0015 §4.3–§4.5).
//!
//! Pure data: no I/O, no clock. The field catalog is the embedded `fields.toml`; the
//! function registry is the single source of truth for every name the SQQ type checker
//! accepts besides fields.

pub mod datasets;
pub mod fields;
pub mod functions;

pub use datasets::{DatasetId, DatasetInfo, DatasetProbe};
pub use fields::{
    catalog_error, field, field_prefix_exists, fields, fields_catalog_json, search, FieldDef,
    FieldKind, ParamDef, ParamType, PeriodModel, PitSemantics, ValueType, CATALOG_VERSION,
    COMMON_PARAMS, RESERVED_NAMESPACES,
};
pub use functions::{
    function, functions, functions_registry_json, rolling_alias, Axis, FnExample, FnParamDef,
    FnParamType, FunctionDef, ReturnType, FUNCTIONS_VERSION, ROLLING_REDUCERS,
};
