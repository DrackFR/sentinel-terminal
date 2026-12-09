//! SQQ (SQuant Query) compiler — SPEC-0015 M1.
//!
//! Pure: no I/O, no clock, no database driver. Text (or canonical AST JSON) goes through
//! [`lexer`] → [`parser`] (canonical [`ast`]) → [`typeck`] (typed [`ir`], PIT checks in
//! [`pit`]) → [`planner`] (frames + node CTEs) → [`sqlgen`] (injection-safe SQL text with bound
//! parameters) → [`CompiledQuery`]. [`explain()`] renders the provenance view.
//!
//! The executor (M2, SPEC-0009 worker) registers [`CompiledQuery::inputs`] as Arrow tables,
//! binds [`CompiledQuery::params`] positionally (`$1..$n`), runs [`CompiledQuery::sql`] on a
//! read-only DuckDB connection, renames the positional result columns `c0..cN` with
//! [`CompiledQuery::output_schema`], and adds the run-time schema metadata keys.

pub mod ast;
pub mod dates;
pub mod error;
pub mod explain;
pub mod ir;
pub mod lexer;
pub mod parser;
pub mod pit;
pub mod planner;
pub mod sqlgen;
pub mod typeck;

use std::path::Path;

pub use ast::{QueryAst, AST_VERSION};
pub use error::{ErrorCode, QueryError, Span};
pub use explain::explain;
pub use parser::parse;
pub use planner::{InputColumn, InputSource, InputTable};
pub use sqlgen::{SqlParam, SqlValue};
pub use typeck::QueryKwargs;

use crate::catalog::{DatasetId, DatasetProbe};

/// Compiler input (§4.8).
#[derive(Debug, Clone, Copy)]
pub struct CompileInput<'a> {
    /// Canonical AST.
    pub ast: &'a QueryAst,
    /// Datasets present in the store.
    pub datasets: &'a DatasetProbe,
    /// Host-provided canonical Parquet root (read-only).
    pub parquet_root: &'a Path,
}

/// Compiler output (§4.8).
#[derive(Debug, Clone)]
pub struct CompiledQuery {
    /// DuckDB SQL, deterministic text.
    pub sql: String,
    /// Bound parameters (`$1..$n`); every user value is here, never in `sql`.
    pub params: Vec<SqlParam>,
    /// Arrow input tables the executor registers before running `sql`.
    pub inputs: Vec<InputTable>,
    /// Output schema; result columns are positional (`c0..cN`).
    pub output_schema: arrow_schema::Schema,
    /// `SHA-256(canonical AST JSON ‖ CATALOG_VERSION ‖ FUNCTIONS_VERSION)`.
    pub query_hash: [u8; 32],
    /// Datasets read.
    pub datasets: Vec<DatasetId>,
    /// Canonical SQQ text (for `explain`).
    pub canonical_sqq: String,
    /// `as_of` summary.
    pub anchor_summary: String,
    /// PIT predicate notes (for `explain`).
    pub pit_notes: Vec<String>,
    /// Resolution notes: relative dates, `let` expansion (for `explain`).
    pub notes: Vec<String>,
}

impl CompiledQuery {
    /// Hex `query_hash`.
    #[must_use]
    pub fn query_hash_hex(&self) -> String {
        hex::encode(self.query_hash)
    }
}

/// Compiles a canonical AST (`as_of` must be in the AST; see [`compile_with`] for kwargs).
pub fn compile(input: CompileInput<'_>) -> Result<CompiledQuery, QueryError> {
    compile_with(input, &QueryKwargs::default())
}

/// Compiles with Python-side keyword arguments merged in (`E301`/`E302`).
pub fn compile_with(
    input: CompileInput<'_>,
    kwargs: &QueryKwargs,
) -> Result<CompiledQuery, QueryError> {
    let merged = typeck::apply_kwargs(input.ast, kwargs)?;
    let typed = typeck::check(&merged, input.datasets, kwargs)?;
    pit::validate(&typed)?;
    let plan = planner::plan(&typed, input.datasets, input.parquet_root)?;
    let query_hash = merged.query_hash()?;
    Ok(CompiledQuery {
        sql: plan.sql,
        params: plan.params,
        inputs: plan.inputs,
        output_schema: plan.output_schema,
        query_hash,
        datasets: typed.datasets.iter().copied().collect(),
        canonical_sqq: ast::query_to_sqq(&merged),
        anchor_summary: planner::anchor_summary(&typed.anchor),
        pit_notes: plan.pit_notes,
        notes: typed.notes,
    })
}

/// Convenience: parse + compile.
pub fn compile_text(
    text: &str,
    datasets: &DatasetProbe,
    parquet_root: &Path,
) -> Result<CompiledQuery, QueryError> {
    let ast = parse(text)?;
    compile(CompileInput {
        ast: &ast,
        datasets,
        parquet_root,
    })
}
