//! SQQ (SQuant Query) compiler — SPEC-0015 M1.
//!
//! Pure: no I/O, no clock, no database driver. Text (or canonical AST JSON) goes through
//! [`lexer`] → [`parser`] (canonical [`ast`]) → [`validate`] (one pass for every AST, whatever
//! its origin) → [`typeck`] (typed [`ir`], PIT checks in [`pit`]) → [`planner`] (frames +
//! node CTEs) → [`sqlgen`] (injection-safe SQL text with bound parameters) →
//! [`CompiledQuery`]. [`explain()`] renders the provenance view.
//!
//! The executor (M2, SPEC-0009 worker) registers [`CompiledQuery::inputs`] as Arrow tables,
//! binds [`CompiledQuery::params`] positionally (`$1..$n`), runs [`CompiledQuery::sql`] on a
//! read-only DuckDB connection, renames the positional result columns `c0..cN` with
//! [`CompiledQuery::output_schema`], and adds the run-time schema metadata keys.

pub mod ast;
pub mod bounds;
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
pub mod validate;

#[cfg(test)]
mod stack_tests;

use std::path::Path;
use std::sync::mpsc::{self, RecvTimeoutError, SyncSender, TrySendError};
use std::sync::{Mutex, PoisonError};
use std::time::Duration;

pub use ast::{QueryAst, AST_VERSION};
pub use error::{ErrorCode, QueryError, Span};
pub use explain::explain;
pub use planner::{InputColumn, InputSource, InputTable, PlanRead, FY1_RULE};
pub use sqlgen::{SqlParam, SqlValue};
pub use typeck::QueryKwargs;
pub use validate::AstStats;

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
    /// Planner scan and lookup nodes that read a time-gated dataset, each with its single
    /// knowledge cut-off predicate (§7 structural cut-off criterion).
    pub reads: Vec<PlanRead>,
    /// Size of every stage of this compilation (see [`CompileStats`]).
    pub stats: CompileStats,
}

/// Sizes measured while compiling one query. Each is bounded by construction:
/// `expanded_nodes ≤ 20,000` ([`validate`]), `typed_nodes` by the type checker's running
/// budget, and the planner's steps, CTEs, SQL bytes and parameters by its budgets.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct CompileStats {
    /// Expression nodes as written.
    pub ast_nodes: u64,
    /// Expression nodes after `let` expansion (one running total over all roots).
    pub expanded_nodes: u64,
    /// Typed nodes built.
    pub typed_nodes: usize,
    /// Planner evaluations (memo misses).
    pub plan_steps: usize,
    /// CTEs emitted.
    pub ctes: usize,
    /// SQL bytes.
    pub sql_bytes: usize,
    /// Bound parameters.
    pub params: usize,
}

impl CompiledQuery {
    /// Hex `query_hash`.
    #[must_use]
    pub fn query_hash_hex(&self) -> String {
        hex::encode(self.query_hash)
    }
}

/// Stack reserved for the compiler worker thread (virtual memory; committed only as used).
///
/// Every pass is bounded by construction ([`validate`]: depth ≤ 64, ≤ 20,000 expanded nodes;
/// running budgets in the type checker and the planner), so the stack actually used is
/// small and bounded; this dedicated stack is defence in depth, not the mechanism.
pub const COMPILER_STACK_BYTES: usize = 16 * 1024 * 1024;
/// Requests that may wait for the compiler worker; a full queue fails fast (`E400`).
pub const COMPILER_QUEUE: usize = 64;
/// Per-request deadline. On expiry the caller gets `E400` and the worker is retired (its late
/// result is dropped), so one slow request cannot stall the ones after it.
pub const COMPILE_DEADLINE: Duration = Duration::from_secs(10);

type Job = Box<dyn FnOnce() + Send + 'static>;

/// The lazily started, long-lived compiler worker: ONE thread with [`COMPILER_STACK_BYTES`]
/// of stack, fed by a bounded channel of [`COMPILER_QUEUE`] requests. No new dependency
/// (`std::thread` + `std::sync::mpsc`).
///
/// * Queue full: the call fails `E400` ("compiler busy") without waiting.
/// * The thread cannot be spawned: `E400` ("compiler unavailable"); the work never runs on
///   the caller's stack instead.
/// * A panic inside a request is caught on the worker and becomes `E400` ("internal compiler
///   error") with no payload, so nothing from the query leaks; the worker keeps serving.
/// * Deadline ([`COMPILE_DEADLINE`]) expired: `E400`; the worker is retired (its sender is
///   dropped, so it exits after the request in hand) and the next call starts a new one.
/// * Shutdown: the worker only blocks on its channel and owns no resources; it ends with the
///   process, or when it is retired.
static WORKER: Mutex<Option<SyncSender<Job>>> = Mutex::new(None);

fn compiler_error(what: &str) -> QueryError {
    QueryError::new(
        ErrorCode::QueryTooLarge,
        Span::default(),
        format!("compiler resource limit: {what}"),
    )
}

fn worker_sender() -> Result<SyncSender<Job>, QueryError> {
    let mut guard = WORKER.lock().unwrap_or_else(PoisonError::into_inner);
    if let Some(tx) = guard.as_ref() {
        return Ok(tx.clone());
    }
    let (tx, rx) = mpsc::sync_channel::<Job>(COMPILER_QUEUE);
    std::thread::Builder::new()
        .name("sqq-compiler".to_owned())
        .stack_size(COMPILER_STACK_BYTES)
        .spawn(move || {
            while let Ok(job) = rx.recv() {
                job();
            }
        })
        .map_err(|_| compiler_error("compiler unavailable (thread could not be started)"))?;
    *guard = Some(tx.clone());
    Ok(tx)
}

fn retire_worker() {
    let mut guard = WORKER.lock().unwrap_or_else(PoisonError::into_inner);
    *guard = None;
}

/// Runs `f` on the compiler worker and waits for its result (see [`WORKER`]).
pub(crate) fn run_on_compiler<T: Send + 'static>(
    f: impl FnOnce() -> Result<T, QueryError> + Send + 'static,
) -> Result<T, QueryError> {
    let (rtx, rrx) = mpsc::sync_channel::<Result<T, QueryError>>(1);
    let job: Job = Box::new(move || {
        let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(f))
            .unwrap_or_else(|_| Err(compiler_error("internal compiler error")));
        let _ = rtx.send(r);
    });
    match worker_sender()?.try_send(job) {
        Ok(()) => {}
        Err(TrySendError::Full(_)) => {
            return Err(compiler_error("compiler busy (request queue full)"));
        }
        Err(TrySendError::Disconnected(job)) => {
            // The worker has exited: start a fresh one, once.
            retire_worker();
            worker_sender()?
                .try_send(job)
                .map_err(|_| compiler_error("compiler busy (request queue full)"))?;
        }
    }
    match rrx.recv_timeout(COMPILE_DEADLINE) {
        Ok(r) => r,
        Err(RecvTimeoutError::Timeout) => {
            retire_worker();
            Err(compiler_error("compile deadline exceeded"))
        }
        Err(RecvTimeoutError::Disconnected) => Err(compiler_error("internal compiler error")),
    }
}

/// Parses SQQ text into the canonical AST and validates it ([`validate`]), on the compiler
/// worker.
pub fn parse(src: &str) -> Result<QueryAst, QueryError> {
    if src.len() > lexer::MAX_QUERY_BYTES {
        // Fails `E104` before any copy or hop.
        return parser::parse(src);
    }
    let src = src.to_owned();
    run_on_compiler(move || {
        let ast = parser::parse(&src)?;
        validate::validate_ast(&ast)?;
        Ok(ast)
    })
}

/// Compiles a canonical AST (`as_of` must be in the AST; see [`compile_with`] for kwargs).
pub fn compile(input: CompileInput<'_>) -> Result<CompiledQuery, QueryError> {
    compile_with(input, &QueryKwargs::default())
}

/// Compiles with Python-side keyword arguments merged in (`E301`/`E302`), on the compiler
/// worker (the inputs are copied to it).
pub fn compile_with(
    input: CompileInput<'_>,
    kwargs: &QueryKwargs,
) -> Result<CompiledQuery, QueryError> {
    let ast = input.ast.clone();
    let probe = input.datasets.clone();
    let root = input.parquet_root.to_path_buf();
    let kwargs = kwargs.clone();
    run_on_compiler(move || {
        compile_on_current_thread(
            CompileInput {
                ast: &ast,
                datasets: &probe,
                parquet_root: &root,
            },
            &kwargs,
        )
    })
}

/// [`compile_with`] on the calling thread (crate-internal: the stack-margin test).
pub(crate) fn compile_on_current_thread(
    input: CompileInput<'_>,
    kwargs: &QueryKwargs,
) -> Result<CompiledQuery, QueryError> {
    let merged = typeck::apply_kwargs(input.ast, kwargs)?;
    let stats = validate::validate_ast(&merged)?;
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
        reads: plan.reads,
        stats: CompileStats {
            ast_nodes: stats.ast_nodes,
            expanded_nodes: stats.expanded_nodes,
            typed_nodes: typed.typed_nodes,
            plan_steps: plan.stats.steps,
            ctes: plan.stats.ctes,
            sql_bytes: plan.stats.sql_bytes,
            params: plan.stats.params,
        },
    })
}

/// Convenience: parse + compile, on the compiler worker.
pub fn compile_text(
    text: &str,
    datasets: &DatasetProbe,
    parquet_root: &Path,
) -> Result<CompiledQuery, QueryError> {
    if text.len() > lexer::MAX_QUERY_BYTES {
        // Fails `E104` before any copy or hop.
        parser::parse(text)?;
    }
    let text = text.to_owned();
    let probe = datasets.clone();
    let root = parquet_root.to_path_buf();
    run_on_compiler(move || compile_text_on_current_thread(&text, &probe, &root))
}

/// Parses and compiles on the calling thread (crate-internal: the stack-margin test).
pub(crate) fn compile_text_on_current_thread(
    text: &str,
    datasets: &DatasetProbe,
    parquet_root: &Path,
) -> Result<CompiledQuery, QueryError> {
    let ast = parser::parse(text)?;
    compile_on_current_thread(
        CompileInput {
            ast: &ast,
            datasets,
            parquet_root,
        },
        &QueryKwargs::default(),
    )
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod tests {
    use super::*;

    #[test]
    fn a_panicking_request_becomes_a_typed_error_and_the_worker_survives() {
        let r: Result<(), QueryError> =
            run_on_compiler(|| panic!("secret query text must not leak"));
        let e = r.unwrap_err();
        assert_eq!(e.code, ErrorCode::QueryTooLarge);
        assert!(e.message.contains("internal compiler error"), "{e}");
        assert!(!e.message.contains("secret"), "{e}");
        // The worker keeps serving.
        let ok: Result<u32, QueryError> = run_on_compiler(|| Ok(7));
        assert_eq!(ok.unwrap(), 7);
    }
}
