//! Planner: typed IR → frames and node CTEs → DuckDB SQL (SPEC-0015 §4.7, §4.8).
//!
//! Evaluation model. Every expression is evaluated over a *frame*: a CTE with one row per
//! evaluation point and the columns
//! `fk` (row key), `pk` (parent row key), `d` (output date), `figi`, `ps` (period slot),
//! `t` (observation date), `tts` (`eval_ts(t)`), `cut` (knowledge cut-off), `k` (step
//! distance). The root frame has `t = d` and `cut = eval_ts(d)` (`pit rolling`) or `as_of`
//! (`pit fixed`). Windows, lags, fills, cumulative reducers and `of(...)` derive child frames
//! from their parent; a child never has a later cut-off than its parent.
//!
//! Every non-scalar IR node becomes a CTE `n<i>(fk, v, ...)` over one frame. Every dataset
//! row is gated twice: once by the scan (`known_at <= as_of`) and once per frame row
//! (`known_at <= f.cut`), so the zero look-ahead invariant is visible in the SQL text.

use std::collections::{BTreeSet, HashMap};
use std::fmt::Write as _;
use std::path::Path;
use std::sync::Arc;

use arrow_schema::{DataType, Field, Schema, TimeUnit};
use jiff::civil::Date;

use super::ast::{Adjust, BinOp, Freq, MetaKind, Pit, SetOp};
use super::dates::{self, eval_ts_ns, Anchor};
use super::error::{ErrorCode, QResult, QueryError, Span};
use super::ir::{
    fiscal_ordinal, meta_col, CumOp, DeltaKind, EstPeriod, FaPeriod, FieldNode, LeafSpec, Lit,
    Node, PeriodSel, ScalarFn, TExpr, TItem, TQuery, TUniverse, TsOp, Ty, Window, XsOp,
};
use super::lexer::DUnit;
use super::sqlgen::{ParamRef, Params, Sql, SqlParam};
use crate::catalog::{DatasetId, DatasetProbe};
use crate::sqlf;

/// Arrow-ready column of an input table built by the compiler.
#[derive(Debug, Clone, PartialEq)]
pub enum InputColumn {
    /// Int32 values.
    Int32(Vec<i32>),
    /// Int64 values.
    Int64(Vec<i64>),
    /// Date32 values (days since epoch).
    Date32(Vec<i32>),
    /// Boolean values.
    Bool(Vec<bool>),
}

/// Where an input table's rows come from.
#[derive(Debug, Clone, PartialEq)]
pub enum InputSource {
    /// Rows computed by the compiler (one column per schema field, same order).
    Inline(Vec<InputColumn>),
    /// Rows of the named project portfolios, materialised by `squant.portfolio` (M2).
    Portfolios(Vec<String>),
    /// Members of the named host watchlists (`WatchlistSource`, M2/M3).
    Watchlists(Vec<String>),
}

/// An Arrow table the executor registers under `name` before running the SQL.
#[derive(Debug, Clone, PartialEq)]
pub struct InputTable {
    /// Table name referenced by the SQL.
    pub name: &'static str,
    /// Arrow schema.
    pub schema: Schema,
    /// Row source.
    pub source: InputSource,
}

/// Planner output.
#[derive(Debug, Clone)]
pub struct Plan {
    /// SQL text.
    pub sql: String,
    /// Bound parameters in `$n` order.
    pub params: Vec<SqlParam>,
    /// Input tables.
    pub inputs: Vec<InputTable>,
    /// Output schema (SQL result columns are positional; apply these names by position).
    pub output_schema: Schema,
    /// PIT predicate summary for `explain`.
    pub pit_notes: Vec<String>,
    /// Planner nodes that read a time-gated dataset, each with its cut-off predicate.
    pub reads: Vec<PlanRead>,
    /// Size counters of this plan (see [`PlanStats`]).
    pub stats: PlanStats,
}

/// Planner budgets (§4.6.12 `E400`): every pass is bounded by construction and fails fast.
///
/// Expression evaluations are memoised per (frame, structural identity), so a subtree is
/// planned once per frame; these caps are the backstop for anything still super-linear.
pub const MAX_PLAN_STEPS: usize = 200_000;
/// Maximum generated SQL text (upper bound tracked while building).
pub const MAX_SQL_BYTES: usize = 8 * 1024 * 1024;
/// Maximum CTEs in one query.
pub const MAX_CTES: usize = 20_000;
/// Maximum distinct bound parameters.
pub const MAX_PARAMS: usize = 20_000;

/// Size counters of a plan.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct PlanStats {
    /// Expression evaluations that missed the memo.
    pub steps: usize,
    /// CTEs emitted.
    pub ctes: usize,
    /// Generated SQL bytes.
    pub sql_bytes: usize,
    /// Bound parameters.
    pub params: usize,
}

/// A planner scan or lookup node that reads a dataset with a knowledge column.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlanRead {
    /// Planner node (scan CTE, lookup, factor, universe, ...).
    pub node: String,
    /// Dataset CTE read.
    pub dataset: String,
    /// `scan` (outer bound `<= as_of`) or `lookup` (per-row cut-off).
    pub kind: &'static str,
    /// Knowledge cut-off predicates carried by the node (exactly one expected).
    pub predicates: Vec<String>,
}

#[derive(Debug, Clone, Copy)]
struct Frame {
    id: usize,
    /// Step calendar for lags/fills/cumulative reducers (0 = base weekday calendar).
    sc: usize,
    /// Universe CTE carrying `member.*` columns.
    carrier: Option<usize>,
    /// Whether the observation date `t` can differ from the evaluation date `d` (window,
    /// step and fill frames); `xs.*` and `member.*` then use membership valid at `t`.
    anchored: bool,
}

#[derive(Debug, Clone, Default)]
struct Val {
    sql: Sql,
    deps: Vec<usize>,
    q: Vec<Sql>,
}

impl Val {
    fn of(sql: Sql) -> Self {
        Self {
            sql,
            deps: Vec::new(),
            q: Vec::new(),
        }
    }

    fn merge(&mut self, other: &Val) {
        for d in &other.deps {
            if !self.deps.contains(d) {
                self.deps.push(*d);
            }
        }
        self.q.extend(other.q.iter().cloned());
    }
}

struct Planner<'a> {
    q: &'a TQuery,
    probe: &'a DatasetProbe,
    root: &'a Path,
    params: Params,
    ctes: Vec<(Sql, Sql)>,
    names: BTreeSet<String>,
    next: usize,
    cache: HashMap<String, usize>,
    asof: ParamRef,
    figis: Option<Vec<String>>,
    bars_years: (i64, i64),
    scan_start: Date,
    multi_node: Option<usize>,
    needs_base: bool,
    pit_notes: Vec<String>,
    reads: Vec<PlanRead>,
    /// Per-(frame, structural identity) evaluation memo.
    memo: HashMap<(usize, usize, bool, Option<usize>, u128), Val>,
    steps: usize,
    sql_bytes: usize,
}

fn over_budget(what: &str) -> QueryError {
    QueryError::too_large(what, Span::default()).with_hint(
        "the query expands to too much SQL; share subexpressions, use fewer nested lags or a narrower `screen`",
    )
}

/// Plans a typed query.
pub fn plan(q: &TQuery, probe: &DatasetProbe, root: &Path) -> QResult<Plan> {
    let mut params = Params::default();
    let asof = params.int("as_of_ns", q.anchor.as_of_ns());
    // Calendars.
    let cals = build_calendars(q)?;
    let scan_start = cals.scan_start;
    let figis = q.universe.explicit_figis().map(|mut s| {
        s.extend(q.lookups.iter().cloned());
        s.into_iter().collect::<Vec<_>>()
    });
    let mut p = Planner {
        q,
        probe,
        root,
        params,
        ctes: Vec::new(),
        names: BTreeSet::new(),
        next: 0,
        cache: HashMap::new(),
        asof,
        figis,
        bars_years: (
            i64::from(scan_start.year()) - 1,
            i64::from(cals.max_date.year()),
        ),
        scan_start,
        multi_node: None,
        needs_base: false,
        pit_notes: Vec::new(),
        reads: Vec::new(),
        memo: HashMap::new(),
        steps: 0,
        sql_bytes: 0,
    };
    let body = p.build()?;
    p.check_budget()?;
    let mut sql = Sql::new();
    sql.s("WITH\n");
    let n = p.ctes.len();
    for (i, (name, def)) in p.ctes.iter().enumerate() {
        sql.a(name).s(" AS (\n  ").a(def).s("\n)");
        sql.s(if i + 1 < n { ",\n" } else { "\n" });
    }
    sql.a(&body);
    let mut inputs = vec![cals.table(p.needs_base)];
    if let Some(names) = portfolio_names(&q.universe) {
        inputs.push(InputTable {
            name: "sq_portfolio",
            schema: Schema::new(vec![
                Field::new("portfolio", DataType::Utf8, false),
                Field::new("figi", DataType::Utf8, false),
                Field::new("quantity", DataType::Float64, true),
                Field::new("weight", DataType::Float64, true),
                Field::new("effective_date", DataType::Date32, false),
            ]),
            source: InputSource::Portfolios(names),
        });
    }
    if let Some(names) = watchlist_names(&q.universe) {
        inputs.push(InputTable {
            name: "sq_watchlist",
            schema: Schema::new(vec![
                Field::new("name", DataType::Utf8, false),
                Field::new("figi", DataType::Utf8, false),
            ]),
            source: InputSource::Watchlists(names),
        });
    }
    let output_schema = p.output_schema();
    let mut pit_notes = vec![match q.pit {
        Pit::Rolling => "pit rolling: cut-off per root row = eval_ts(d) = min(as_of, end of d); child frames keep cut <= parent cut".to_owned(),
        Pit::Fixed => "pit fixed: cut-off = as_of for every row".to_owned(),
    }];
    pit_notes.push(
        "every dataset scan filters known_at <= as_of; every lookup filters known_at <= f.cut"
            .to_owned(),
    );
    pit_notes.extend(p.pit_notes.iter().cloned());
    if sql.len_bound() > MAX_SQL_BYTES {
        return Err(over_budget("generated SQL larger than 8 MiB"));
    }
    let text = sql.render();
    let stats = PlanStats {
        steps: p.steps,
        ctes: p.ctes.len(),
        sql_bytes: text.len(),
        params: p.params.len(),
    };
    Ok(Plan {
        sql: text,
        params: p.params.into_vec(),
        inputs,
        output_schema,
        pit_notes,
        reads: p.reads,
        stats,
    })
}

fn portfolio_names(u: &TUniverse) -> Option<Vec<String>> {
    let mut out = BTreeSet::new();
    walk_universe(u, &mut |x| {
        if let TUniverse::Portfolio { name, .. } = x {
            out.insert(name.clone());
        }
    });
    (!out.is_empty()).then(|| out.into_iter().collect())
}

fn watchlist_names(u: &TUniverse) -> Option<Vec<String>> {
    let mut out = BTreeSet::new();
    walk_universe(u, &mut |x| {
        if let TUniverse::Watchlist { name } = x {
            out.insert(name.clone());
        }
    });
    (!out.is_empty()).then(|| out.into_iter().collect())
}

fn walk_universe<'u>(u: &'u TUniverse, f: &mut dyn FnMut(&'u TUniverse)) {
    f(u);
    match u {
        TUniverse::Screen { base, .. }
        | TUniverse::Listing { base, .. }
        | TUniverse::Primary { base } => walk_universe(base, f),
        TUniverse::Set { l, r, .. } => {
            walk_universe(l, f);
            walk_universe(r, f);
        }
        _ => {}
    }
}

// ---------------------------------------------------------------------------------------
// Calendars
// ---------------------------------------------------------------------------------------

struct Calendars {
    /// (cal id, idx, date as epoch day, eval_ts_ns, out)
    rows: Vec<(i32, i32, i32, i64, bool)>,
    base: Vec<(i32, i32, i32, i64, bool)>,
    scan_start: Date,
    max_date: Date,
}

impl Calendars {
    fn table(&self, with_base: bool) -> InputTable {
        let all: Vec<&(i32, i32, i32, i64, bool)> = if with_base {
            self.base.iter().chain(self.rows.iter()).collect()
        } else {
            self.rows.iter().collect()
        };
        InputTable {
            name: "sq_calendar",
            schema: Schema::new(vec![
                Field::new("cal", DataType::Int32, false),
                Field::new("idx", DataType::Int32, false),
                Field::new("date", DataType::Date32, false),
                Field::new("eval_ts_ns", DataType::Int64, false),
                Field::new("out", DataType::Boolean, false),
            ]),
            source: InputSource::Inline(vec![
                InputColumn::Int32(all.iter().map(|r| r.0).collect()),
                InputColumn::Int32(all.iter().map(|r| r.1).collect()),
                InputColumn::Date32(all.iter().map(|r| r.2).collect()),
                InputColumn::Int64(all.iter().map(|r| r.3).collect()),
                InputColumn::Bool(all.iter().map(|r| r.4).collect()),
            ]),
        }
    }
}

/// One calendar row with every conversion checked (`E127`; nothing clamped).
fn cal_row(
    cal: usize,
    idx: usize,
    d: Date,
    as_of_ns: i64,
    out: bool,
    span: Span,
) -> QResult<(i32, i32, i32, i64, bool)> {
    let d = dates::check_date(d, span, "calendar date")?;
    let cal = i32::try_from(cal).map_err(|_| dates::out_of_range(span, "calendar id"))?;
    let idx = i32::try_from(idx).map_err(|_| dates::out_of_range(span, "calendar index"))?;
    let day = i32::try_from(dates::epoch_day(d))
        .map_err(|_| dates::out_of_range(span, "calendar date"))?;
    let ts = eval_ts_ns(d, as_of_ns)
        .ok_or_else(|| dates::out_of_range(span, "eval_ts of a calendar date"))?;
    Ok((cal, idx, day, ts, out))
}

fn build_calendars(q: &TQuery) -> QResult<Calendars> {
    let as_of_ns = q.anchor.as_of_ns();
    let mut rows = Vec::new();
    let mut min_date: Option<Date> = None;
    let mut max_date = q.anchor.date;
    let used: BTreeSet<usize> = std::iter::once(1)
        .chain(q.items.iter().map(|i| i.cal))
        .collect();
    for (ci, spec) in q.calendars.iter().enumerate() {
        if ci == 0 || !used.contains(&ci) {
            continue;
        }
        // E127 spans point at the stage or item that produced the calendar (review N8).
        let span = q.cal_spans.get(ci).copied().unwrap_or_default();
        let main = dates::calendar(spec.lo, spec.hi, spec.freq, span)?;
        let first = main.first().copied().unwrap_or(spec.lo);
        let prefix_n = q.cal_prefix.get(ci).copied().unwrap_or(0);
        let prefix = dates::calendar_prefix(first, prefix_n, spec.freq, span)?;
        let mut idx = 0usize;
        for d in prefix {
            rows.push(cal_row(ci, idx, d, as_of_ns, false, span)?);
            min_date = Some(min_date.map_or(d, |m: Date| m.min(d)));
            idx += 1;
        }
        for d in main {
            rows.push(cal_row(ci, idx, d, as_of_ns, true, span)?);
            min_date = Some(min_date.map_or(d, |m: Date| m.min(d)));
            max_date = max_date.max(d);
            idx += 1;
        }
        if rows.len() > dates::MAX_CALENDAR_ROWS {
            return Err(super::error::QueryError::too_large(
                "evaluation calendars longer than 40,000 rows",
                Span::default(),
            ));
        }
    }
    let first = min_date.unwrap_or(q.anchor.date);
    // The scan start is produced by the construct with the largest look-back.
    let lspan = q.lookback_span;
    let back = q
        .lookback_days
        .checked_add(7)
        .and_then(i64::checked_neg)
        .ok_or_else(|| dates::out_of_range(lspan, "scan start"))?;
    let scan_start =
        dates::add_days(first, back).ok_or_else(|| dates::out_of_range(lspan, "scan start"))?;
    let scan_start = dates::check_date(
        scan_start,
        lspan,
        "the first scanned date (as_of minus the look-back)",
    )?;
    let base_dates = dates::calendar(scan_start, max_date, Freq::D, lspan)?;
    let mut base = Vec::with_capacity(base_dates.len());
    for (i, d) in base_dates.iter().enumerate() {
        base.push(cal_row(0, i, *d, as_of_ns, true, lspan)?);
    }
    Ok(Calendars {
        rows,
        base,
        scan_start,
        max_date,
    })
}

// ---------------------------------------------------------------------------------------
// Planner
// ---------------------------------------------------------------------------------------

/// The fragment that decides FY1/FQ1 for `est.*` (§4.6.7, A1-r2). It is a constant: the same
/// text in every query, independent of the other items (invariance criterion, §7).
/// The FY1 actual-exists cut-off predicate, shared by [`FY1_RULE`] and the recorded read.
macro_rules! fy1_cut {
    () => {
        "a.known_at <= f.cut"
    };
}

pub const FY1_RULE: &str = concat!(
    "CASE WHEN w.odi IS NULL THEN w.period_end >= f.t ELSE NOT EXISTS (SELECT 1 FROM ds_fact a WHERE a.open_data_id = w.odi AND a.fiscal_year = w.fiscal_year AND a.fiscal_period = w.fiscal_period AND ",
    fy1_cut!(),
    ") END"
);

/// Cache-key fragment of a list of expressions (their structural identities).
fn ids(es: &[TExpr]) -> String {
    let mut out = String::with_capacity(es.len() * 33);
    for e in es {
        let _ = write!(out, "{:032x},", e.h);
    }
    out
}

fn cast_lit(p: &mut Params, l: &Lit) -> Sql {
    match l {
        Lit::I64(v) => sqlf!(p.int("literal", *v)),
        Lit::F64(v) => sqlf!(p.float("literal", *v)),
        Lit::Utf8(v) => sqlf!(p.text("literal", v)),
        Lit::Bool(v) => sqlf!(p.boolean("literal", *v)),
        Lit::Date(d) => sqlf!(p.date("literal", *d)),
        Lit::Ts(v) => sqlf!(p.int("literal_ns", *v)),
        Lit::Null => Sql::of("NULL"),
    }
}

impl<'a> Planner<'a> {
    fn id(&mut self) -> usize {
        self.next += 1;
        self.next
    }

    fn push_cte(&mut self, name: Sql, body: Sql) {
        self.sql_bytes = usize::try_from(self.sql_bytes as u128 + body.len_bound() as u128)
            .unwrap_or(usize::MAX);
        self.ctes.push((name, body));
    }

    /// Fails fast (`E400`) once a running budget is crossed.
    fn check_budget(&self) -> QResult<()> {
        if self.steps > MAX_PLAN_STEPS {
            return Err(over_budget("more than 200,000 planner steps"));
        }
        if self.sql_bytes > MAX_SQL_BYTES {
            return Err(over_budget("generated SQL larger than 8 MiB"));
        }
        if self.ctes.len() > MAX_CTES {
            return Err(over_budget("more than 20,000 CTEs"));
        }
        if self.params.len() > MAX_PARAMS {
            return Err(over_budget("more than 20,000 bound parameters"));
        }
        Ok(())
    }

    /// Materialises a value that is about to be used more than once: short SQL is kept
    /// inline, anything longer becomes one CTE column, so SQL size stays linear.
    fn shared(&mut self, fr: &Frame, e: &TExpr, v: Val) -> QResult<Val> {
        if v.sql.len_bound() <= 96 {
            return Ok(v);
        }
        let key = format!("shared|{}.{}|{:032x}", fr.id, fr.sc, e.h);
        let joins = self.joins(&v.deps);
        let body = sqlf!(
            "SELECT f.fk, ",
            v.sql.clone(),
            " AS v FROM f",
            fr.id,
            " f",
            joins
        );
        let id = self.node(key, &mut |_, _| Ok(body.clone()))?;
        Ok(Val {
            sql: sqlf!("n", id, ".v"),
            deps: vec![id],
            q: v.q,
        })
    }

    fn ensure(&mut self, name: &'static str) -> bool {
        self.names.insert(name.to_owned())
    }

    fn cut_own(&self) -> Sql {
        match self.q.pit {
            Pit::Rolling => Sql::of("least(s.eval_ts_ns, p.cut)"),
            Pit::Fixed => Sql::of("p.cut"),
        }
    }

    fn figi_filter(&mut self, alias: &'static str) -> Sql {
        let Some(figis) = self.figis.clone() else {
            return Sql::new();
        };
        let items: Vec<Sql> = figis
            .iter()
            .map(|f| sqlf!(self.params.text("figi", f)))
            .collect();
        sqlf!(" AND ", alias, ".figi IN (", Sql::join(&items, ", "), ")")
    }

    // ---- datasets ----------------------------------------------------------------------

    fn ds_bars(&mut self) {
        if !self.ensure("ds_bars") {
            return;
        }
        let (y0, y1) = self.bars_years;
        let (p0, p1) = (
            self.params.int("year_from", y0),
            self.params.int("year_to", y1),
        );
        let ff = self.figi_filter("x");
        let mut body = sqlf!(
            "SELECT x.figi, CAST(DATE '1970-01-01' + CAST(x.timestamp_ns // 86400000000000 AS INTEGER) AS DATE) AS day, x.timestamp_ns, x.open, x.high, x.low, x.close, x.volume, x.known_at_ns\n  FROM read_parquet("
        );
        body.parquet_glob(self.root, DatasetId::RawOhlcv);
        let cut = self.record(
            "ds_bars",
            "raw_ohlcv",
            "scan",
            sqlf!("x.known_at_ns <= ", self.asof),
        );
        body.a(&sqlf!(
            ", hive_partitioning = true, union_by_name = true) x\n  WHERE ",
            cut,
            " AND x.year BETWEEN ",
            p0,
            " AND ",
            p1,
            ff
        ));
        self.push_cte(Sql::of("ds_bars"), body);
        self.pit_notes.push(format!(
            "raw_ohlcv: known_at_ns <= as_of, partitions year {y0}..{y1}{}; every version is kept and each lookup takes the latest version known by its cut-off",
            if self.figis.is_some() {
                ", figi IN (explicit ids)"
            } else {
                ""
            }
        ));
    }

    fn ds_ca(&mut self) {
        if !self.ensure("ds_ca") {
            return;
        }
        let y0 = self
            .params
            .int("year_from", i64::from(self.scan_start.year()));
        let ff = self.figi_filter("e");
        let mut body = Sql::of("SELECT e.figi, e.kind, e.ex_date, e.known_at, e.ratio_numerator AS rn, e.ratio_denominator AS rd, e.cash_amount, e.currency, CAST(date_diff('day', DATE '1970-01-01', e.ex_date) AS BIGINT) * 86400000000000 AS ex_ns\n  FROM read_parquet(");
        body.parquet_glob(self.root, DatasetId::CorporateActions);
        let cut = self.record(
            "ds_ca",
            "corporate_actions",
            "scan",
            sqlf!("e.known_at <= ", self.asof),
        );
        body.a(&sqlf!(
            ", hive_partitioning = true, union_by_name = true) e\n  WHERE ",
            cut,
            " AND e.year >= ",
            y0,
            ff
        ));
        self.push_cte(Sql::of("ds_ca"), body);
        self.pit_notes.push("corporate_actions: known_at <= as_of; an event adjusts a row only if known_at <= f.cut and ex_date 00:00Z <= f.cut".to_owned());
    }

    /// Corporate actions with their split factor and the previous bar of the ex-date
    /// (timestamp and first-known instant). The cash factor needs the previous close as
    /// known by each lookup's cut-off, so it is computed in [`Planner::factor`].
    fn sq_caf(&mut self) {
        self.ds_ca();
        self.ds_bars();
        if !self.ensure("sq_caf") {
            return;
        }
        const RATIO: &str = "CASE WHEN e.kind IN ('split', 'bonus') THEN CASE WHEN e.rn > 0 AND e.rd > 0 AND isfinite(e.rn) AND isfinite(e.rd) AND e.rn / e.rd > 1 THEN e.rd / e.rn END WHEN e.kind = 'reverse_split' THEN CASE WHEN e.rn > 0 AND e.rd > 0 AND isfinite(e.rn) AND isfinite(e.rd) AND e.rn / e.rd < 1 THEN e.rd / e.rn END ELSE 1.0 END";
        let body = sqlf!(
            "SELECT e.figi, e.kind, e.ex_date, e.known_at, e.ex_ns, e.cash_amount, pb.pts, pb.pka,\n    ",
            RATIO,
            " AS sf\n  FROM ds_ca e\n  LEFT JOIN LATERAL (SELECT b.timestamp_ns AS pts, min(b.known_at_ns) AS pka FROM ds_bars b WHERE b.figi = e.figi AND b.timestamp_ns < e.ex_ns GROUP BY b.timestamp_ns ORDER BY b.timestamp_ns DESC LIMIT 1) pb ON TRUE"
        );
        self.push_cte(Sql::of("sq_caf"), body);
    }

    /// Product of visible adjustment factors for events with `ex_date` in `(lo, hi]` (or
    /// `> lo`). A cash event is visible once its previous-close bar is known by the cut-off
    /// (PIT-stricter than `sentinel_core`, §4.7); its factor uses the latest version of that
    /// bar known by the cut-off. An event `sentinel_core` would reject yields NULL.
    fn factor(&mut self, lo: &'static str, hi: Option<&'static str>) -> Option<Sql> {
        let mode = self.q.adjust?;
        if mode == Adjust::Raw {
            return None;
        }
        self.sq_caf();
        let hi_sql = match hi {
            Some(h) => sqlf!(" AND e.ex_date <= ", h),
            None => Sql::new(),
        };
        let s = match mode {
            Adjust::SplitAdjusted => {
                let ce = self.record("factor", "sq_caf", "lookup", Sql::of("e.known_at <= f.cut"));
                sqlf!(
                    "(SELECT CASE WHEN count(*) = 0 THEN 1.0 WHEN bool_or(e.sf IS NULL) THEN NULL ELSE product(e.sf) END FROM sq_caf e WHERE e.figi = f.figi AND e.ex_date > ",
                    lo,
                    hi_sql,
                    " AND ",
                    ce,
                    " AND e.ex_ns <= f.cut AND e.kind NOT IN ('dividend', 'jcp'))"
                )
            }
            _ => {
                let ce = self.record("factor", "sq_caf", "lookup", Sql::of("e.known_at <= f.cut"));
                let cb = self.record(
                    "factor previous close",
                    "ds_bars",
                    "lookup",
                    Sql::of("b.known_at_ns <= f.cut"),
                );
                sqlf!(
                    "(SELECT CASE WHEN count(*) = 0 THEN 1.0 WHEN bool_or(z.x IS NULL) THEN NULL ELSE product(z.x) END FROM (SELECT CASE WHEN e.kind IN ('dividend', 'jcp') THEN CASE WHEN e.pts IS NULL THEN 1.0 WHEN e.cash_amount > 0 AND isfinite(e.cash_amount) AND pc.close > 0 AND e.cash_amount < pc.close THEN 1.0 - e.cash_amount / pc.close END ELSE e.sf END AS x FROM sq_caf e LEFT JOIN LATERAL (SELECT b.close FROM ds_bars b WHERE b.figi = e.figi AND b.timestamp_ns = e.pts AND ",
                    cb,
                    " ORDER BY b.known_at_ns DESC LIMIT 1) pc ON TRUE WHERE e.figi = f.figi AND e.ex_date > ",
                    lo,
                    hi_sql,
                    " AND ",
                    ce,
                    " AND e.ex_ns <= f.cut AND (e.kind NOT IN ('dividend', 'jcp') OR e.pts IS NULL OR e.pka <= f.cut)) z)"
                )
            }
        };
        Some(s)
    }

    fn split_factor(&mut self) -> Option<Sql> {
        let mode = self.q.adjust?;
        if mode == Adjust::Raw {
            return None;
        }
        self.sq_caf();
        let ce = self.record(
            "split factor",
            "sq_caf",
            "lookup",
            Sql::of("e.known_at <= f.cut"),
        );
        Some(sqlf!(
            "(SELECT CASE WHEN count(*) = 0 THEN 1.0 WHEN bool_or(e.sf IS NULL) THEN NULL ELSE product(e.sf) END FROM sq_caf e WHERE e.figi = f.figi AND e.ex_date > f.t AND ",
            ce,
            " AND e.ex_ns <= f.cut AND e.kind NOT IN ('dividend', 'jcp'))"
        ))
    }

    fn simple_ds(
        &mut self,
        name: &'static str,
        d: DatasetId,
        cols: &'static str,
        pit: &'static str,
        extra: Sql,
    ) {
        if !self.ensure(name) {
            return;
        }
        let mut body = sqlf!("SELECT ", cols, "\n  FROM read_parquet(");
        body.parquet_glob(self.root, d);
        let cut = self.record(name, d.name(), "scan", sqlf!("x.", pit, " <= ", self.asof));
        body.a(&sqlf!(
            ", hive_partitioning = false, union_by_name = true) x\n  WHERE ",
            cut,
            extra
        ));
        self.push_cte(Sql::of(name), body);
        self.pit_notes.push(format!("{}: {pit} <= as_of", d.name()));
    }

    fn ds_em(&mut self) {
        self.simple_ds(
            "ds_em",
            DatasetId::EntityMap,
            "x.figi, x.open_data_id, x.lei, x.mic, x.asset_class, x.country, x.currency, x.sector, x.name, x.valid_from, x.valid_to, x.known_at",
            "known_at",
            Sql::new(),
        );
    }

    /// Root-date source (`0` = `sq_rd`, else an anchor CTE `a<n>` with `(d, tts, cut)`).
    fn rd(src: usize) -> Sql {
        if src == 0 {
            Sql::of("sq_rd")
        } else {
            sqlf!("a", src)
        }
    }

    /// Entity map rows valid at each source date, known by its cut-off (latest version per
    /// (figi, valid_from), greatest valid_from wins).
    fn emd(&mut self, src: usize) -> Sql {
        self.ds_em();
        let name = if src == 0 {
            Sql::of("sq_emd")
        } else {
            sqlf!("m", src)
        };
        let key = format!("emd|{src}");
        if self.cache.contains_key(&key) {
            return name;
        }
        self.cache.insert(key, src);
        let cm = self.record(
            "entity map per date",
            "ds_em",
            "lookup",
            Sql::of("m.known_at <= r.cut"),
        );
        // §4.7 validity intervals: latest version per (figi, valid_from) known by the
        // cut-off, then the row with the greatest valid_from <= d, then ITS valid_to.
        self.push_cte(
            name.clone(),
            sqlf!(
                "SELECT g.d, g.cut, g.figi, g.open_data_id, g.lei, g.mic, g.asset_class, g.country, g.currency, g.sector, g.name\n  FROM (SELECT y.* FROM (SELECT r.d, r.cut, m.figi, m.open_data_id, m.lei, m.mic, m.asset_class, m.country, m.currency, m.sector, m.name, m.valid_from, m.valid_to, row_number() OVER (PARTITION BY r.d, r.cut, m.figi, m.valid_from ORDER BY m.known_at DESC) AS rn\n        FROM ",
                Self::rd(src),
                " r JOIN ds_em m ON ",
                cm,
                " AND m.valid_from <= r.d) y\n    WHERE y.rn = 1\n    QUALIFY row_number() OVER (PARTITION BY y.d, y.cut, y.figi ORDER BY y.valid_from DESC) = 1) g\n  WHERE g.valid_to IS NULL OR g.valid_to > g.d"
            ),
        );
        name
    }

    /// Bars of CUR instruments (`asset_class=CUR` partitions, years up to the last
    /// evaluation date). Pairs are resolved per lookup from `entity_map` (§4.3 provisional
    /// FX contract).
    fn sq_fx(&mut self) {
        self.ds_em();
        if !self.ensure("sq_fx") {
            return;
        }
        let y1 = self.params.int("year_to", self.bars_years.1);
        let mut body = Sql::of("SELECT x.figi, CAST(DATE '1970-01-01' + CAST(x.timestamp_ns // 86400000000000 AS INTEGER) AS DATE) AS day, x.timestamp_ns, x.close, x.known_at_ns\n  FROM read_parquet(");
        body.parquet_glob(self.root, DatasetId::RawOhlcv);
        let cut = self.record(
            "sq_fx",
            "raw_ohlcv (CUR)",
            "scan",
            sqlf!("x.known_at_ns <= ", self.asof),
        );
        body.a(&sqlf!(
            ", hive_partitioning = true, union_by_name = true) x\n  WHERE ",
            cut,
            " AND x.asset_class = 'CUR' AND x.year <= ",
            y1
        ));
        self.push_cte(Sql::of("sq_fx"), body);
        self.pit_notes.push("FX: entity_map rows with asset_class 'CUR' and name '<BASE><QUOTE>' (latest version known by the cut-off), bars of asset_class=CUR partitions known by the cut-off; direct pair, then inverse".to_owned());
    }

    /// Latest FX close for `pair` dated on or before `day`, as known by `f.cut`.
    fn fx_lookup(&mut self, pair: Sql, day: &'static str) -> Sql {
        self.sq_fx();
        let cm = self.record(
            "fx mapping",
            "ds_em",
            "lookup",
            Sql::of("m.known_at <= f.cut"),
        );
        let cb = self.record(
            "fx bar",
            "sq_fx",
            "lookup",
            Sql::of("b.known_at_ns <= f.cut"),
        );
        // §4.7 validity intervals: for each bar, the CUR mapping row with the greatest
        // valid_from <= bar day (latest version per (figi, valid_from) known by the cut-off)
        // governs; the bar counts only if that row names the pair and is still valid.
        sqlf!(
            "(SELECT g.r, g.dt, g.ka FROM (SELECT b.close AS r, b.day AS dt, b.timestamp_ns AS bts, b.known_at_ns AS bka, greatest(b.known_at_ns, m.known_at) AS ka, m.name AS nm, m.valid_to AS vt FROM sq_fx b JOIN (SELECT y.figi, y.name, y.known_at, y.valid_from, y.valid_to FROM (SELECT m.figi, m.name, m.known_at, m.valid_from, m.valid_to, row_number() OVER (PARTITION BY m.figi, m.valid_from ORDER BY m.known_at DESC) AS rn FROM ds_em m WHERE m.asset_class = 'CUR' AND ",
            cm,
            ") y WHERE y.rn = 1) m ON m.figi = b.figi AND m.valid_from <= b.day WHERE b.day <= ",
            day,
            " AND ",
            cb,
            " QUALIFY row_number() OVER (PARTITION BY b.figi, b.timestamp_ns, b.known_at_ns ORDER BY m.valid_from DESC) = 1) g WHERE g.nm = ",
            pair,
            " AND (g.vt IS NULL OR g.vt > g.dt) ORDER BY g.dt DESC, g.bts DESC, g.bka DESC LIMIT 1)"
        )
    }

    fn metric_filter(&mut self, metrics: &[&'static str], col: &'static str) -> Sql {
        let items: Vec<Sql> = metrics
            .iter()
            .map(|m| sqlf!(self.params.text("metric", m)))
            .collect();
        sqlf!(" AND x.", col, " IN (", Sql::join(&items, ", "), ")")
    }

    fn collect_metrics(
        &self,
        pred: &dyn Fn(&LeafSpec) -> Option<&'static str>,
    ) -> Vec<&'static str> {
        let mut out: BTreeSet<&'static str> = BTreeSet::new();
        let mut visit = |e: &TExpr| {
            e.walk(&mut |x| {
                if let Node::Field(f) = &x.node {
                    if let Some(m) = pred(&f.spec) {
                        out.insert(m);
                    }
                }
            });
        };
        for it in self.q.items.iter().chain(self.q.keys.iter()) {
            visit(&it.expr);
        }
        if let Some(w) = &self.q.where_pred {
            visit(w);
        }
        if let Some((o, _)) = &self.q.order {
            visit(o);
        }
        let mut screens: Vec<&TExpr> = Vec::new();
        walk_universe(&self.q.universe, &mut |u| {
            if let TUniverse::Screen { pred, .. } = u {
                screens.push(pred);
            }
        });
        for e in screens {
            visit(e);
        }
        out.into_iter().collect()
    }

    fn ds_fund(&mut self) {
        if self.names.contains("ds_fund") {
            return;
        }
        let mut metrics = self.collect_metrics(&|s| match s {
            LeafSpec::Fund { metric, .. } => Some(*metric),
            _ => None,
        });
        if metrics.is_empty() {
            metrics.push("revenue");
        }
        let extra = if metrics.len() <= 32 {
            self.metric_filter(&metrics, "metric")
        } else {
            Sql::new()
        };
        if self.probe.has_column(DatasetId::FundamentalsPit, "figi") {
            self.simple_ds(
                "ds_fund",
                DatasetId::FundamentalsPit,
                "x.open_data_id, x.figi, x.metric, x.period_end, x.fiscal_period, CAST(x.fiscal_year AS BIGINT) AS fiscal_year, x.value, x.currency, x.vintage_id, x.known_at",
                "known_at",
                extra,
            );
        } else {
            self.simple_ds(
                "ds_fund",
                DatasetId::FundamentalsPit,
                "x.open_data_id, CAST(NULL AS VARCHAR) AS figi, x.metric, x.period_end, x.fiscal_period, CAST(x.fiscal_year AS BIGINT) AS fiscal_year, x.value, x.currency, x.vintage_id, x.known_at",
                "known_at",
                extra,
            );
        }
    }

    /// Every reported (entity, period) of `fundamentals_pit`, of any metric (§4.6.7 FY1
    /// rule). It reads the whole dataset with only the `as_of` bound, so the FY1 choice never
    /// depends on the other items of the query.
    fn ds_fact(&mut self) {
        self.simple_ds(
            "ds_fact",
            DatasetId::FundamentalsPit,
            "x.open_data_id, CAST(x.fiscal_year AS BIGINT) AS fiscal_year, x.fiscal_period, x.known_at",
            "known_at",
            Sql::new(),
        );
    }

    fn ds_est(&mut self) {
        if self.names.contains("ds_est") {
            return;
        }
        let metrics = self.collect_metrics(&|s| match s {
            LeafSpec::Est { metric, .. } | LeafSpec::EstHorizon { metric, .. } => Some(*metric),
            _ => None,
        });
        let extra = self.metric_filter(&metrics, "metric");
        self.simple_ds(
            "ds_est",
            DatasetId::EstimatesPit,
            "x.open_data_id, x.figi, x.metric, CAST(x.fiscal_year AS BIGINT) AS fiscal_year, x.fiscal_period, x.period_end, x.source, x.mean, x.median, x.high, x.low, x.count, x.std, x.currency, x.vintage_id, x.known_at",
            "known_at",
            extra,
        );
    }

    // ---- universes ---------------------------------------------------------------------

    fn root_dates(&mut self) {
        if !self.ensure("sq_rd") {
            return;
        }
        let cals = self.output_cals();
        let mut s = Sql::of("SELECT c.date AS d, c.eval_ts_ns AS tts, ");
        match self.q.pit {
            Pit::Rolling => s.s("c.eval_ts_ns"),
            Pit::Fixed => s.p(self.asof),
        };
        s.s(" AS cut");
        for c in &cals {
            s.s(", bool_or(c.cal = ").u(*c).s(") AS m").u(*c);
        }
        s.s("\n  FROM sq_calendar c\n  WHERE c.out AND c.cal IN (");
        let list: Vec<Sql> = cals.iter().map(|c| sqlf!(*c)).collect();
        s.a(&Sql::join(&list, ", "));
        s.s(")\n  GROUP BY c.date, c.eval_ts_ns");
        self.push_cte(Sql::of("sq_rd"), s);
    }

    fn output_cals(&self) -> Vec<usize> {
        let mut s: BTreeSet<usize> = self.q.items.iter().map(|i| i.cal).collect();
        if s.is_empty() || !self.q.keys.is_empty() {
            s.insert(1);
        }
        s.into_iter().collect()
    }

    fn universe(&mut self, u: &TUniverse) -> QResult<usize> {
        self.universe_in(u, 0)
    }

    /// Builds universe `u` evaluated at the dates of source `src` (`0` = output dates, else
    /// the anchor CTE `a<src>`), each with its own cut-off. Output columns: `d`, `cut`,
    /// `figi` and, for carrying universes, `weight`/`quantity`/`market_value`/`rank` and `q`.
    fn universe_in(&mut self, u: &TUniverse, src: usize) -> QResult<usize> {
        self.root_dates();
        // Keyed on the node's address inside the (immutable, plan-long) typed query: O(1),
        // where a `Debug` key would print the whole subtree (predicates and catalog entries
        // included) at every nesting level.
        let key = format!("uinst|{src}|{:x}", std::ptr::from_ref(u) as usize);
        if let Some(id) = self.cache.get(&key) {
            return Ok(*id);
        }
        let rd = Self::rd(src);
        let body: Sql = match u {
            TUniverse::Ids { figis, leis, odis } => {
                let mut parts: Vec<Sql> = Vec::new();
                if !figis.is_empty() {
                    let items: Vec<Sql> = figis
                        .iter()
                        .map(|f| sqlf!(self.params.text("figi", f)))
                        .collect();
                    parts.push(sqlf!(
                        "SELECT r.d, r.cut, x.figi FROM ",
                        rd.clone(),
                        " r CROSS JOIN (SELECT unnest([",
                        Sql::join(&items, ", "),
                        "]) AS figi) x"
                    ));
                }
                if !leis.is_empty() || !odis.is_empty() {
                    let emd = self.emd(src);
                    let l: Vec<Sql> = leis
                        .iter()
                        .map(|v| sqlf!(self.params.text("lei", v)))
                        .collect();
                    let o: Vec<Sql> = odis
                        .iter()
                        .map(|v| sqlf!(self.params.text("open_data_id", v)))
                        .collect();
                    let mut cond: Vec<Sql> = Vec::new();
                    if !l.is_empty() {
                        cond.push(sqlf!("e.lei IN (", Sql::join(&l, ", "), ")"));
                    }
                    if !o.is_empty() {
                        cond.push(sqlf!("e.open_data_id IN (", Sql::join(&o, ", "), ")"));
                    }
                    parts.push(sqlf!(
                        "SELECT e.d, e.cut, e.figi FROM ",
                        emd,
                        " e WHERE ",
                        Sql::join(&cond, " OR ")
                    ));
                }
                Sql::join(&parts, "\n  UNION\n  ")
            }
            TUniverse::Members { index } => {
                let i = self.params.text("index_id", index);
                self.simple_ds(
                    "ds_idx",
                    DatasetId::IndexMembershipPit,
                    "x.index_id, x.figi, x.valid_from, x.valid_to, x.known_at",
                    "known_at",
                    sqlf!(" AND x.index_id = ", i),
                );
                let cx = self.record(
                    "index membership",
                    "ds_idx",
                    "lookup",
                    Sql::of("x.known_at <= r.cut"),
                );
                // §4.7 validity intervals (review N6): the governing row per (figi, d) is the
                // greatest valid_from <= d among the latest known versions; ITS valid_to
                // decides membership (a later removal is never masked by an older open row).
                sqlf!(
                    "SELECT g.d, g.cut, g.figi FROM (SELECT y.* FROM (SELECT r.d, r.cut, x.figi, x.valid_from, x.valid_to, row_number() OVER (PARTITION BY r.d, r.cut, x.figi, x.valid_from ORDER BY x.known_at DESC) AS rn\n    FROM ",
                    rd,
                    " r JOIN ds_idx x ON x.index_id = ",
                    i,
                    " AND ",
                    cx,
                    " AND x.valid_from <= r.d) y\n    WHERE y.rn = 1\n    QUALIFY row_number() OVER (PARTITION BY y.d, y.cut, y.figi ORDER BY y.valid_from DESC) = 1) g\n  WHERE g.valid_to IS NULL OR g.valid_to > g.d"
                )
            }
            TUniverse::Watchlist { name } => {
                let n = self.params.text("watchlist", name);
                sqlf!(
                    "SELECT r.d, r.cut, w.figi FROM ",
                    rd,
                    " r JOIN sq_watchlist w ON w.name = ",
                    n,
                    "\n  GROUP BY r.d, r.cut, w.figi"
                )
            }
            TUniverse::Screen { base, pred } => {
                let b = self.universe_in(base, src)?;
                let carrier = base.carrier().map(|_| b);
                let fid = self.id();
                let frame = Frame {
                    id: fid,
                    sc: 1,
                    carrier,
                    anchored: false,
                };
                self.push_cte(
                    sqlf!("f", fid),
                    sqlf!(
                        "SELECT row_number() OVER (ORDER BY u.d, u.cut, u.figi) AS fk, 0 AS pk, u.d, u.figi, 0 AS ps, u.d AS t, r.tts, r.cut, 0 AS k\n  FROM u",
                        b,
                        " u JOIN ",
                        rd,
                        " r ON r.d = u.d AND r.cut = u.cut"
                    ),
                );
                let v = self.eval(&frame, pred)?;
                let joins = self.joins(&v.deps);
                sqlf!(
                    "SELECT b.* FROM f",
                    fid,
                    " f",
                    joins,
                    "\n  JOIN u",
                    b,
                    " b ON b.d = f.d AND b.cut = f.cut AND b.figi = f.figi\n  WHERE coalesce(",
                    v.sql,
                    ", false)"
                )
            }
            TUniverse::HoldingsOdi { holder, at } => {
                let h = self.params.text("holder_id", holder);
                self.simple_ds(
                    "ds_hold",
                    DatasetId::HoldingsPit,
                    "x.holder_id, x.figi, x.report_date, x.quantity, x.weight, x.market_value, x.vintage_id, x.known_at",
                    "known_at",
                    sqlf!(" AND x.holder_id = ", h),
                );
                let ch = self.record(
                    "holdings",
                    "ds_hold",
                    "lookup",
                    Sql::of("x.known_at <= r.cut"),
                );
                let at_sql = match at {
                    Some(d) => sqlf!(self.params.date("holdings_at", *d)),
                    None => Sql::of("r.d"),
                };
                // Latest report_date among rows known by the cut-off; within it, the vintage
                // with the latest knowledge (all of its rows known by the cut-off).
                sqlf!(
                    "SELECT z.d, z.cut, z.figi, coalesce(z.weight, z.market_value / sum(z.market_value) OVER (PARTITION BY z.d, z.cut)) AS weight, z.quantity, z.market_value,\n    CASE WHEN coalesce(z.weight, z.market_value / sum(z.market_value) OVER (PARTITION BY z.d, z.cut)) IS NULL THEN ['weight_unavailable'] END AS q\n  FROM (SELECT y.*, dense_rank() OVER (PARTITION BY y.d, y.cut ORDER BY y.vka DESC, y.vintage_id DESC) AS vr\n        FROM (SELECT r.d, r.cut, x.figi, x.weight, x.quantity, x.market_value, x.report_date, x.vintage_id, max(x.report_date) OVER (PARTITION BY r.d, r.cut) AS mrd, max(x.known_at) OVER (PARTITION BY r.d, r.cut, x.report_date, x.vintage_id) AS vka\n              FROM ",
                    rd,
                    " r JOIN ds_hold x ON x.holder_id = ",
                    h,
                    " AND ",
                    ch,
                    " AND x.report_date <= ",
                    at_sql,
                    ") y\n        WHERE y.report_date = y.mrd) z\n  WHERE z.vr = 1"
                )
            }
            TUniverse::Portfolio { name, at } => {
                self.ds_bars();
                let n = self.params.text("portfolio", name);
                // §4.7.1 (A1-r2): rolling = least(at ?? d, d); fixed = (at ?? d) <= date(as_of).
                let bound = match (self.q.pit, at) {
                    (Pit::Rolling, Some(d)) => {
                        sqlf!("least(", self.params.date("holdings_at", *d), ", r.d)")
                    }
                    (Pit::Rolling, None) | (Pit::Fixed, None) => Sql::of("r.d"),
                    (Pit::Fixed, Some(d)) => sqlf!(self.params.date("holdings_at", *d)),
                };
                let fixed = match self.q.pit {
                    Pit::Fixed => sqlf!(
                        " AND x.effective_date <= ",
                        self.params.date("as_of_date", self.q.anchor.date)
                    ),
                    Pit::Rolling => Sql::new(),
                };
                let cb = self.record(
                    "portfolio close",
                    "ds_bars",
                    "lookup",
                    Sql::of("b.known_at_ns <= p.cut"),
                );
                sqlf!(
                    "SELECT p.d, p.cut, p.figi, coalesce(p.weight, p.quantity * px.close / sum(p.quantity * px.close) OVER (PARTITION BY p.d, p.cut)) AS weight, p.quantity, CAST(NULL AS DOUBLE) AS market_value,\n    list_concat(['unversioned_user_data'], list_concat(CASE WHEN coalesce(p.weight, p.quantity * px.close) IS NULL THEN ['weight_unavailable'] ELSE [] END, CASE WHEN bool_or(p.weight IS NULL AND px.close IS NULL) OVER (PARTITION BY p.d, p.cut) THEN ['weights_partial'] ELSE [] END)) AS q\n  FROM (SELECT z.d, z.cut, z.figi, z.weight, z.quantity FROM (SELECT r.d, r.cut, x.figi, x.weight, x.quantity, dense_rank() OVER (PARTITION BY r.d, r.cut ORDER BY x.effective_date DESC) AS rk\n          FROM ",
                    rd.clone(),
                    " r JOIN sq_portfolio x ON x.portfolio = ",
                    n,
                    " AND x.weight IS NOT NULL AND x.effective_date <= ",
                    bound.clone(),
                    fixed.clone(),
                    ") z WHERE z.rk = 1\n        UNION ALL\n        SELECT r.d, r.cut, x.figi, CAST(NULL AS DOUBLE) AS weight, sum(x.quantity) AS quantity\n          FROM ",
                    rd,
                    " r JOIN sq_portfolio x ON x.portfolio = ",
                    n,
                    " AND x.weight IS NULL AND x.effective_date <= ",
                    bound,
                    fixed,
                    "\n          GROUP BY r.d, r.cut, x.figi HAVING sum(x.quantity) <> 0) p\n  LEFT JOIN LATERAL (SELECT b.close FROM ds_bars b WHERE b.figi = p.figi AND b.day <= p.d AND ",
                    cb,
                    " ORDER BY b.timestamp_ns DESC, b.known_at_ns DESC LIMIT 1) px ON TRUE"
                )
            }
            TUniverse::PeersSector { anchor } => {
                let emd = self.emd(src);
                let a = self.params.text("figi", anchor);
                sqlf!(
                    "SELECT e.d, e.cut, e.figi FROM ",
                    emd.clone(),
                    " e JOIN ",
                    emd,
                    " a ON a.d = e.d AND a.cut = e.cut AND a.figi = ",
                    a,
                    "\n  WHERE e.sector = a.sector AND e.asset_class = a.asset_class AND e.figi <> ",
                    a
                )
            }
            TUniverse::PeersCurated { anchor, scheme } => {
                let a = self.params.text("figi", anchor);
                let s = self.params.text("peer_scheme", scheme);
                self.simple_ds(
                    "ds_peers",
                    DatasetId::Peers,
                    "x.figi, x.peer_figi, x.scheme, x.rank, x.valid_from, x.valid_to, x.known_at",
                    "known_at",
                    Sql::new(),
                );
                let cp = self.record(
                    "curated peers",
                    "ds_peers",
                    "lookup",
                    Sql::of("x.known_at <= r.cut"),
                );
                sqlf!(
                    "SELECT g.d, g.cut, g.peer_figi AS figi, CAST(g.rank AS BIGINT) AS rank FROM (SELECT y.* FROM (SELECT r.d, r.cut, x.peer_figi, x.rank, x.valid_from, x.valid_to, row_number() OVER (PARTITION BY r.d, r.cut, x.peer_figi, x.valid_from ORDER BY x.known_at DESC) AS rn\n    FROM ",
                    rd,
                    " r JOIN ds_peers x ON x.figi = ",
                    a,
                    " AND x.scheme = ",
                    s,
                    " AND ",
                    cp,
                    " AND x.valid_from <= r.d) y\n    WHERE y.rn = 1\n    QUALIFY row_number() OVER (PARTITION BY y.d, y.cut, y.peer_figi ORDER BY y.valid_from DESC) = 1) g\n  WHERE g.valid_to IS NULL OR g.valid_to > g.d"
                )
            }
            TUniverse::All { kwargs } => {
                let emd = self.emd(src);
                let mut conds: Vec<Sql> = Vec::new();
                for (col, vals) in kwargs {
                    let items: Vec<Sql> = vals
                        .iter()
                        .map(|v| sqlf!(self.params.text("attribute", v)))
                        .collect();
                    conds.push(sqlf!("e.", *col, " IN (", Sql::join(&items, ", "), ")"));
                }
                sqlf!(
                    "SELECT e.d, e.cut, e.figi FROM ",
                    emd,
                    " e WHERE ",
                    Sql::join(&conds, " AND ")
                )
            }
            TUniverse::Listing { base, mic } => {
                let b = self.universe_in(base, src)?;
                let emd = self.emd(src);
                let m = self.params.text("mic", mic);
                sqlf!(
                    "SELECT b.d, b.cut, s.figi FROM u",
                    b,
                    " b JOIN ",
                    emd.clone(),
                    " e ON e.d = b.d AND e.cut = b.cut AND e.figi = b.figi JOIN ",
                    emd.clone(),
                    " s ON s.d = b.d AND s.cut = b.cut AND s.open_data_id = e.open_data_id AND s.mic = ",
                    m,
                    "\n  UNION\n  SELECT b.d, b.cut, b.figi FROM u",
                    b,
                    " b JOIN ",
                    emd,
                    " e ON e.d = b.d AND e.cut = b.cut AND e.figi = b.figi WHERE e.open_data_id IS NULL AND e.mic = ",
                    m
                )
            }
            TUniverse::Primary { base } => {
                let b = self.universe_in(base, src)?;
                let emd = self.emd(src);
                self.ds_bars();
                self.needs_base = true;
                let n63 = self.params.int("weekdays", 63);
                let cb = self.record(
                    "primary turnover",
                    "ds_bars",
                    "lookup",
                    Sql::of("x.known_at_ns <= r.cut"),
                );
                sqlf!(
                    "SELECT y.d, y.cut, y.figi FROM (SELECT b.d, b.cut, b.figi, row_number() OVER (PARTITION BY b.d, b.cut, coalesce(e.open_data_id, 'FIGI:' || b.figi) ORDER BY tv.med DESC NULLS LAST, b.figi) AS rn\n    FROM u",
                    b,
                    " b JOIN ",
                    rd,
                    " r ON r.d = b.d AND r.cut = b.cut\n    LEFT JOIN ",
                    emd,
                    " e ON e.d = b.d AND e.cut = b.cut AND e.figi = b.figi\n    LEFT JOIN LATERAL (SELECT median(v.close * v.volume) AS med FROM (SELECT x.close, x.volume FROM ds_bars x JOIN sq_calendar a ON a.cal = 0 AND a.date = b.d JOIN sq_calendar s ON s.cal = 0 AND s.date = x.day AND s.idx > a.idx - ",
                    n63,
                    " AND s.idx <= a.idx WHERE x.figi = b.figi AND ",
                    cb,
                    " QUALIFY row_number() OVER (PARTITION BY x.timestamp_ns ORDER BY x.known_at_ns DESC) = 1) v) tv ON TRUE) y\n  WHERE y.rn = 1"
                )
            }
            TUniverse::Set { op, l, r } => {
                let a = self.universe_in(l, src)?;
                let b = self.universe_in(r, src)?;
                let kw = match op {
                    SetOp::Union => "UNION",
                    SetOp::Intersect => "INTERSECT",
                    SetOp::Difference => "EXCEPT",
                };
                sqlf!(
                    "SELECT d, cut, figi FROM u",
                    a,
                    "\n  ",
                    kw,
                    "\n  SELECT d, cut, figi FROM u",
                    b
                )
            }
        };
        let id = self.id();
        self.push_cte(sqlf!("u", id), body);
        self.cache.insert(key, id);
        Ok(id)
    }

    /// Anchor CTE `a<n>(d, tts, cut)` of an anchored frame: the distinct observation dates
    /// with their own `eval_ts` and the frame's cut-off.
    fn anchors(&mut self, fr: &Frame) -> usize {
        let key = format!("anchors|{}", fr.id);
        if let Some(id) = self.cache.get(&key) {
            return *id;
        }
        let id = self.id();
        self.push_cte(
            sqlf!("a", id),
            sqlf!("SELECT DISTINCT f.t AS d, f.tts, f.cut FROM f", fr.id, " f"),
        );
        self.cache.insert(key, id);
        id
    }

    // ---- frames ------------------------------------------------------------------------

    fn child(&mut self, parent: &Frame, sc: usize, anchored: bool, body: Sql) -> Frame {
        let id = self.id();
        self.push_cte(sqlf!("f", id), body);
        Frame {
            id,
            sc,
            carrier: parent.carrier,
            anchored,
        }
    }

    /// Records one planner node that reads a time-gated dataset, with its single
    /// knowledge cut-off predicate (surfaced as [`CompiledQuery::reads`]).
    ///
    /// Returns the predicate itself: the caller embeds exactly this value in the SQL, so the
    /// recorded text and the emitted SQL cannot diverge (review N7).
    fn record(&mut self, node: &str, dataset: &str, kind: &'static str, predicate: Sql) -> Sql {
        self.reads.push(PlanRead {
            node: node.to_owned(),
            dataset: dataset.to_owned(),
            kind,
            predicates: vec![predicate.render()],
        });
        predicate
    }

    fn joins(&self, deps: &[usize]) -> Sql {
        let mut s = Sql::new();
        for d in deps {
            s.a(&sqlf!(" LEFT JOIN n", *d, " ON n", *d, ".fk = f.fk"));
        }
        s
    }

    fn node(
        &mut self,
        key: String,
        build: &mut dyn FnMut(&mut Self, usize) -> QResult<Sql>,
    ) -> QResult<usize> {
        if let Some(id) = self.cache.get(&key) {
            return Ok(*id);
        }
        let id = self.id();
        let body = build(self, id)?;
        self.push_cte(sqlf!("n", id), body);
        self.cache.insert(key, id);
        Ok(id)
    }

    // ---- expressions -------------------------------------------------------------------

    /// Evaluates `e` in frame `fr`, memoised on (frame, structural identity) so equal
    /// subtrees are planned once per frame, with the running budgets checked at every miss.
    fn eval(&mut self, fr: &Frame, e: &TExpr) -> QResult<Val> {
        let key = (fr.id, fr.sc, fr.anchored, fr.carrier, e.h);
        if let Some(v) = self.memo.get(&key) {
            return Ok(v.clone());
        }
        self.steps += 1;
        self.check_budget()?;
        let v = self.eval_node(fr, e)?;
        if v.sql.len_bound() > MAX_SQL_BYTES {
            return Err(over_budget("generated SQL larger than 8 MiB"));
        }
        self.memo.insert(key, v.clone());
        Ok(v)
    }

    fn eval_node(&mut self, fr: &Frame, e: &TExpr) -> QResult<Val> {
        Ok(match &e.node {
            Node::Lit(l) => Val::of(cast_lit(&mut self.params, l)),
            Node::Field(f) => self.field(fr, f)?,
            Node::Member(col) => {
                let u = if fr.anchored {
                    let a = self.anchors(fr);
                    let q = self.q;
                    Some(self.universe_in(&q.universe, a)?)
                } else {
                    fr.carrier
                };
                let Some(u) = u else {
                    return Ok(Val::of(Sql::of("NULL")));
                };
                let has_q = !matches!(*col, "rank");
                let key = format!("member|{}|{col}", fr.id);
                let id = self.node(key, &mut |_, _| {
                    Ok(sqlf!(
                        "SELECT f.fk, u.",
                        *col,
                        " AS v",
                        if has_q {
                            ", u.q AS q"
                        } else {
                            ", CAST(NULL AS VARCHAR[]) AS q"
                        },
                        " FROM f",
                        fr.id,
                        " f LEFT JOIN u",
                        u,
                        " u ON u.d = f.t AND u.cut = f.cut AND u.figi = f.figi"
                    ))
                })?;
                Val {
                    sql: sqlf!("n", id, ".v"),
                    deps: vec![id],
                    q: vec![sqlf!("n", id, ".q")],
                }
            }
            Node::Neg(x) => {
                let mut v = self.eval(fr, x)?;
                v.sql = sqlf!("(-", v.sql, ")");
                v
            }
            Node::Not(x) => {
                let mut v = self.eval(fr, x)?;
                v.sql = sqlf!("(NOT ", v.sql, ")");
                v
            }
            Node::Bin(op, a, b) => {
                let mut va = self.eval(fr, a)?;
                let vb = self.eval(fr, b)?;
                let sql = if *op == BinOp::Pow {
                    sqlf!("pow(", va.sql.clone(), ", ", vb.sql.clone(), ")")
                } else {
                    let o = match op {
                        BinOp::Add => " + ",
                        BinOp::Sub => " - ",
                        BinOp::Mul => " * ",
                        BinOp::Div => " / ",
                        BinOp::Eq => " = ",
                        BinOp::Ne => " <> ",
                        BinOp::Lt => " < ",
                        BinOp::Le => " <= ",
                        BinOp::Gt => " > ",
                        BinOp::Ge => " >= ",
                        BinOp::And => " AND ",
                        BinOp::Or => " OR ",
                        BinOp::Pow => " ^ ",
                    };
                    let (la, lb) = if *op == BinOp::Div && a.ty == Ty::I64 && b.ty == Ty::I64 {
                        (
                            sqlf!("CAST(", va.sql.clone(), " AS DOUBLE)"),
                            vb.sql.clone(),
                        )
                    } else {
                        (va.sql.clone(), vb.sql.clone())
                    };
                    sqlf!("(", la, o, lb, ")")
                };
                va.merge(&vb);
                va.sql = sql;
                va
            }
            Node::DateShift(x, n, unit) => {
                let v0 = self.eval(fr, x)?;
                // The weekday form uses its operand four times: share it (linear SQL).
                let mut v = if *unit == DUnit::B {
                    self.shared(fr, x, v0)?
                } else {
                    v0
                };
                v.sql = match unit {
                    DUnit::B => {
                        let np = self.params.int("weekdays", *n);
                        let e = sqlf!("date_diff('day', DATE '1970-01-01', ", v.sql.clone(), ")");
                        let i = sqlf!(
                            "(5 * ((",
                            e.clone(),
                            " + 3) // 7) + least((",
                            e,
                            " + 3) % 7, 4) + ",
                            np,
                            ")"
                        );
                        sqlf!(
                            "CAST(DATE '1970-01-01' + CAST(7 * (",
                            i.clone(),
                            " // 5) + (",
                            i,
                            " % 5) - 3 AS INTEGER) AS DATE)"
                        )
                    }
                    DUnit::D => sqlf!(
                        "CAST(",
                        v.sql.clone(),
                        " + to_days(",
                        self.params.int("days", *n),
                        ") AS DATE)"
                    ),
                    DUnit::W => sqlf!(
                        "CAST(",
                        v.sql.clone(),
                        " + to_weeks(",
                        self.params.int("weeks", *n),
                        ") AS DATE)"
                    ),
                    DUnit::M => sqlf!(
                        "CAST(",
                        v.sql.clone(),
                        " + to_months(",
                        self.params.int("months", *n),
                        ") AS DATE)"
                    ),
                    DUnit::Q => sqlf!(
                        "CAST(",
                        v.sql.clone(),
                        " + to_months(",
                        self.params.int("months", n * 3),
                        ") AS DATE)"
                    ),
                    DUnit::Y => sqlf!(
                        "CAST(",
                        v.sql.clone(),
                        " + to_years(",
                        self.params.int("years", *n),
                        ") AS DATE)"
                    ),
                };
                v
            }
            Node::In(x, lits, neg) => {
                let mut v = self.eval(fr, x)?;
                let items: Vec<Sql> = lits.iter().map(|l| cast_lit(&mut self.params, l)).collect();
                v.sql = sqlf!(
                    "(",
                    v.sql,
                    if *neg { " NOT IN (" } else { " IN (" },
                    Sql::join(&items, ", "),
                    "))"
                );
                v
            }
            Node::Between(x, lo, hi, neg) => {
                let mut v = self.eval(fr, x)?;
                let a = self.eval(fr, lo)?;
                let b = self.eval(fr, hi)?;
                v.sql = sqlf!(
                    "(",
                    v.sql,
                    if *neg { " NOT BETWEEN " } else { " BETWEEN " },
                    a.sql.clone(),
                    " AND ",
                    b.sql.clone(),
                    ")"
                );
                v.merge(&a);
                v.merge(&b);
                v
            }
            Node::Call(f, args) => self.scalar(fr, *f, args)?,
            Node::TsWin {
                op,
                args,
                win,
                min_obs,
            } => self.ts_win(fr, *op, args, *win, *min_obs)?,
            Node::Cum { op, arg } => self.cum(fr, *op, arg)?,
            Node::Lag { arg, n, own_cut } => self.lag(fr, arg, *n, *own_cut)?,
            Node::Delta {
                kind,
                arg,
                n,
                own_cut,
            } => {
                // Same SQL as the former `x - lag(x)` / `x / lag(x) - 1` trees, with `x`
                // evaluated once per frame.
                let mut va = self.eval(fr, arg)?;
                let vl = self.lag(fr, arg, *n, *own_cut)?;
                match kind {
                    DeltaKind::Diff => {
                        let sql = sqlf!("(", va.sql.clone(), " - ", vl.sql.clone(), ")");
                        va.merge(&vl);
                        va.sql = sql;
                    }
                    DeltaKind::Ratio => {
                        let la = if arg.ty == Ty::I64 {
                            sqlf!("CAST(", va.sql.clone(), " AS DOUBLE)")
                        } else {
                            va.sql.clone()
                        };
                        let ratio = sqlf!("(", la, " / ", vl.sql.clone(), ")");
                        va.merge(&vl);
                        let one = cast_lit(&mut self.params, &Lit::F64(1.0));
                        va.sql = sqlf!("(", ratio, " - ", one, ")");
                    }
                }
                // Nested deltas would otherwise carry ever longer inline SQL (and joins)
                // into every lag frame: share once the text is no longer short.
                self.shared(fr, e, va)?
            }
            Node::Xs { op, args, by } => self.xs(fr, *op, args, by)?,
            Node::Of { figi, arg } => {
                let key = format!("of|{}.{}|{figi}|{:032x}", fr.id, fr.sc, arg.h);
                if let Some(id) = self.cache.get(&key) {
                    return Ok(Val {
                        sql: sqlf!("n", *id, ".v"),
                        deps: vec![*id],
                        q: Vec::new(),
                    });
                }
                let fp = self.params.text("lookup_figi", figi);
                let child = self.child(
                    fr,
                    fr.sc,
                    fr.anchored,
                    sqlf!(
                        "SELECT row_number() OVER (ORDER BY p.fk) AS fk, p.fk AS pk, p.d, ",
                        fp,
                        " AS figi, p.ps, p.t, p.tts, p.cut, 0 AS k\n  FROM f",
                        fr.id,
                        " p"
                    ),
                );
                let child = Frame {
                    carrier: None,
                    ..child
                };
                let x = self.eval(&child, arg)?;
                let joins = self.joins(&x.deps);
                let id = self.node(key, &mut |_, _| {
                    Ok(sqlf!(
                        "SELECT f.pk AS fk, ",
                        x.sql.clone(),
                        " AS v FROM f",
                        child.id,
                        " f",
                        joins.clone()
                    ))
                })?;
                Val {
                    sql: sqlf!("n", id, ".v"),
                    deps: vec![id],
                    q: Vec::new(),
                }
            }
            Node::EvalDate => Val::of(Sql::of("f.d")),
            Node::Fill { arg, steps } => self.fill_generic(fr, arg, *steps)?,
            Node::ItemRef(_) | Node::KeyRef(_) => Val::of(Sql::of("NULL")),
        })
    }

    fn scalar(&mut self, fr: &Frame, f: ScalarFn, args: &[TExpr]) -> QResult<Val> {
        let mut out = Val::default();
        let mut a: Vec<Sql> = Vec::new();
        for x in args {
            let v = self.eval(fr, x)?;
            a.push(v.sql.clone());
            out.merge(&v);
        }
        let g = |i: usize| a.get(i).cloned().unwrap_or_else(|| Sql::of("NULL"));
        let name: Option<&'static str> = match f {
            ScalarFn::Abs => Some("abs"),
            ScalarFn::Sign => Some("sign"),
            ScalarFn::Sqrt => Some("sqrt"),
            ScalarFn::Exp => Some("exp"),
            ScalarFn::Ln => Some("ln"),
            ScalarFn::Log10 => Some("log10"),
            ScalarFn::Ceil => Some("ceil"),
            ScalarFn::Floor => Some("floor"),
            ScalarFn::Mod => Some("fmod"),
            ScalarFn::Pow => Some("pow"),
            ScalarFn::Least => Some("least"),
            ScalarFn::Greatest => Some("greatest"),
            ScalarFn::Coalesce => Some("coalesce"),
            ScalarFn::Lower => Some("lower"),
            ScalarFn::Upper => Some("upper"),
            ScalarFn::Len => Some("length"),
            ScalarFn::Contains => Some("contains"),
            ScalarFn::StartsWith => Some("starts_with"),
            ScalarFn::EndsWith => Some("ends_with"),
            ScalarFn::Concat => Some("concat"),
            ScalarFn::Year => Some("year"),
            ScalarFn::Quarter => Some("quarter"),
            ScalarFn::Month => Some("month"),
            ScalarFn::Day => Some("day"),
            ScalarFn::Weekday => Some("isodow"),
            _ => None,
        };
        out.sql = match (name, f) {
            (Some(n), _) => sqlf!(n, "(", Sql::join(&a, ", "), ")"),
            (None, ScalarFn::Round) => {
                if a.len() > 1 {
                    sqlf!("round(", g(0), ", CAST(", g(1), " AS INTEGER))")
                } else {
                    sqlf!("round(", g(0), ")")
                }
            }
            (None, ScalarFn::Clip) => sqlf!("least(greatest(", g(0), ", ", g(1), "), ", g(2), ")"),
            (None, ScalarFn::IfElse) => {
                sqlf!("CASE WHEN ", g(0), " THEN ", g(1), " ELSE ", g(2), " END")
            }
            (None, ScalarFn::IsNull) => sqlf!("(", g(0), " IS NULL)"),
            (None, ScalarFn::DaysBetween) => sqlf!("date_diff('day', ", g(0), ", ", g(1), ")"),
            _ => Sql::of("NULL"),
        };
        Ok(out)
    }

    fn agg_node(
        &mut self,
        fr: &Frame,
        key: String,
        child: &Frame,
        agg: &dyn Fn(&[Sql]) -> Sql,
        args: &[Val],
        extra: Sql,
    ) -> QResult<Val> {
        let mut deps: Vec<usize> = Vec::new();
        for a in args {
            for d in &a.deps {
                if !deps.contains(d) {
                    deps.push(*d);
                }
            }
        }
        let xs: Vec<Sql> = args.iter().map(|a| a.sql.clone()).collect();
        let joins = self.joins(&deps);
        let body = sqlf!(
            "SELECT f.pk AS fk, ",
            agg(&xs),
            " AS v",
            extra,
            " FROM f",
            child.id,
            " f",
            joins,
            " GROUP BY f.pk"
        );
        let id = self.node(key, &mut |_, _| Ok(body.clone()))?;
        let _ = fr;
        Ok(Val {
            sql: sqlf!("n", id, ".v"),
            deps: vec![id],
            q: Vec::new(),
        })
    }

    fn window_frame(&mut self, fr: &Frame, win: Window) -> Frame {
        self.needs_base = true;
        let key = format!("win|{}|{win:?}", fr.id);
        if let Some(id) = self.cache.get(&key) {
            return Frame {
                id: *id,
                sc: 0,
                carrier: fr.carrier,
                anchored: true,
            };
        }
        let head = "SELECT row_number() OVER (ORDER BY p.fk, s.idx) AS fk, p.fk AS pk, p.d, p.figi, p.ps, s.date AS t, s.eval_ts_ns AS tts, p.cut, ";
        let body = match win {
            Window::Weekdays(n) => {
                let np = self.params.int("weekdays", n);
                sqlf!(
                    head,
                    "a.idx - s.idx AS k\n  FROM f",
                    fr.id,
                    " p JOIN sq_calendar a ON a.cal = 0 AND a.date = p.t JOIN sq_calendar s ON s.cal = 0 AND s.idx <= a.idx AND s.idx > a.idx - ",
                    np
                )
            }
            Window::Span(n, unit) => {
                let (f, v) = match unit {
                    DUnit::D => ("to_days(", n),
                    DUnit::W => ("to_weeks(", n),
                    DUnit::M => ("to_months(", n),
                    DUnit::Q => ("to_months(", n * 3),
                    DUnit::Y | DUnit::B => ("to_years(", n),
                };
                let np = self.params.int("window", v);
                sqlf!(
                    head,
                    "0 AS k\n  FROM f",
                    fr.id,
                    " p JOIN sq_calendar s ON s.cal = 0 AND s.date <= p.t AND s.date > CAST(p.t - ",
                    f,
                    np,
                    ") AS DATE)"
                )
            }
            Window::All => sqlf!(
                head,
                "0 AS k\n  FROM f",
                fr.id,
                " p JOIN sq_calendar s ON s.cal = 0 AND s.date <= p.t"
            ),
        };
        let child = self.child(fr, 0, true, body);
        self.cache.insert(key, child.id);
        child
    }

    fn ts_win(
        &mut self,
        fr: &Frame,
        op: TsOp,
        args: &[TExpr],
        win: Window,
        min_obs: i64,
    ) -> QResult<Val> {
        let child = self.window_frame(fr, win);
        let mut vals = Vec::new();
        for a in args {
            vals.push(self.eval(&child, a)?);
        }
        let mo = if matches!(op, TsOp::First | TsOp::Last | TsOp::Count) {
            Sql::new()
        } else {
            sqlf!(self.params.int("min_obs", min_obs))
        };
        let qp = match op {
            TsOp::Quantile(q) => Some(self.params.float("quantile", q)),
            _ => None,
        };
        let key = format!(
            "tswin|{}.{}|{op:?}|{}|{win:?}|{min_obs}",
            fr.id,
            fr.sc,
            ids(args)
        );
        let agg = move |x: &[Sql]| -> Sql {
            let x0 = x.first().cloned().unwrap_or_else(|| Sql::of("NULL"));
            let x1 = x.get(1).cloned().unwrap_or_else(|| Sql::of("NULL"));
            let guard = |inner: Sql| {
                sqlf!(
                    "CASE WHEN count(",
                    x0.clone(),
                    ") >= ",
                    mo.clone(),
                    " THEN ",
                    inner,
                    " END"
                )
            };
            let pair_guard = |inner: Sql| {
                sqlf!(
                    "CASE WHEN count(CASE WHEN ",
                    x0.clone(),
                    " IS NOT NULL AND ",
                    x1.clone(),
                    " IS NOT NULL THEN 1 END) >= ",
                    mo.clone(),
                    " THEN ",
                    inner,
                    " END"
                )
            };
            let nn = |e: Sql| sqlf!(e, " FILTER (WHERE ", x0.clone(), " IS NOT NULL)");
            match op {
                TsOp::Avg => guard(sqlf!("avg(", x0.clone(), ")")),
                TsOp::Sum => guard(sqlf!("sum(", x0.clone(), ")")),
                TsOp::Min => guard(sqlf!("min(", x0.clone(), ")")),
                TsOp::Max => guard(sqlf!("max(", x0.clone(), ")")),
                TsOp::Median => guard(sqlf!("median(", x0.clone(), ")")),
                TsOp::Std => guard(sqlf!("stddev_samp(", x0.clone(), ")")),
                TsOp::Var => guard(sqlf!("var_samp(", x0.clone(), ")")),
                TsOp::Skew => guard(sqlf!("skewness(", x0.clone(), ")")),
                TsOp::Kurt => guard(sqlf!("kurtosis(", x0.clone(), ")")),
                TsOp::Product => guard(sqlf!("product(", x0.clone(), ")")),
                TsOp::Quantile(_) => match qp {
                    Some(q) => guard(sqlf!("quantile_cont(", x0.clone(), ", ", q, ")")),
                    None => Sql::of("NULL"),
                },
                TsOp::First => nn(sqlf!("arg_min(", x0.clone(), ", f.t)")),
                TsOp::Last => nn(sqlf!("arg_max(", x0.clone(), ", f.t)")),
                TsOp::Count => sqlf!("count(", x0.clone(), ")"),
                TsOp::Cagr => {
                    let first = nn(sqlf!("arg_min(", x0.clone(), ", f.t)"));
                    let last = nn(sqlf!("arg_max(", x0.clone(), ", f.t)"));
                    let days = sqlf!(
                        "date_diff('day', ",
                        nn(Sql::of("min(f.t)")),
                        ", ",
                        nn(Sql::of("max(f.t)")),
                        ")"
                    );
                    sqlf!(
                        "CASE WHEN count(",
                        x0.clone(),
                        ") >= ",
                        mo.clone(),
                        " AND ",
                        first.clone(),
                        " > 0 AND ",
                        days.clone(),
                        " > 0 THEN pow(",
                        last,
                        " / ",
                        first,
                        ", 365.25 / ",
                        days,
                        ") - 1 END"
                    )
                }
                TsOp::Corr => pair_guard(sqlf!("corr(", x0.clone(), ", ", x1.clone(), ")")),
                TsOp::Cov => pair_guard(sqlf!("covar_samp(", x0.clone(), ", ", x1.clone(), ")")),
                TsOp::Beta => pair_guard(sqlf!("regr_slope(", x0.clone(), ", ", x1.clone(), ")")),
                TsOp::Alpha => {
                    pair_guard(sqlf!("regr_intercept(", x0.clone(), ", ", x1.clone(), ")"))
                }
                TsOp::Rsq => pair_guard(sqlf!("regr_r2(", x0.clone(), ", ", x1.clone(), ")")),
            }
        };
        self.agg_node(fr, key, &child, &agg, &vals, Sql::new())
    }

    fn steps_frame(
        &mut self,
        fr: &Frame,
        kind: &'static str,
        n: Option<i64>,
        own_cut: bool,
    ) -> Frame {
        let key = format!("steps|{}.{}|{kind}|{n:?}|{own_cut}", fr.id, fr.sc);
        if let Some(id) = self.cache.get(&key) {
            return Frame {
                id: *id,
                sc: fr.sc,
                carrier: fr.carrier,
                anchored: true,
            };
        }
        let cut = if own_cut {
            self.cut_own()
        } else {
            Sql::of("p.cut")
        };
        let sc = fr.sc;
        let cond = match (kind, n) {
            ("lag", Some(n)) => sqlf!(" AND s.idx = a.idx - ", self.params.int("steps", n)),
            ("fill", Some(n)) => sqlf!(
                " AND s.idx <= a.idx AND s.idx >= a.idx - ",
                self.params.int("steps", n)
            ),
            _ => {
                if sc == 0 {
                    Sql::of(" AND s.idx <= a.idx")
                } else {
                    Sql::of(" AND s.out AND s.idx <= a.idx")
                }
            }
        };
        let body = sqlf!(
            "SELECT row_number() OVER (ORDER BY p.fk, s.idx) AS fk, p.fk AS pk, p.d, p.figi, p.ps, s.date AS t, s.eval_ts_ns AS tts, ",
            cut,
            " AS cut, a.idx - s.idx AS k\n  FROM f",
            fr.id,
            " p JOIN sq_calendar a ON a.cal = ",
            sc,
            " AND a.date = p.t JOIN sq_calendar s ON s.cal = ",
            sc,
            cond
        );
        if sc == 0 {
            self.needs_base = true;
        }
        let child = self.child(fr, sc, true, body);
        self.cache.insert(key, child.id);
        child
    }

    fn cum(&mut self, fr: &Frame, op: CumOp, arg: &TExpr) -> QResult<Val> {
        let child = self.steps_frame(fr, "cum", None, true);
        let x = self.eval(&child, arg)?;
        let decay = match op {
            CumOp::Ewm(d) => Some(self.params.float("ewm_decay", d)),
            _ => None,
        };
        let key = format!("cum|{}.{}|{op:?}|{:032x}", fr.id, fr.sc, arg.h);
        let agg = move |x: &[Sql]| -> Sql {
            let x0 = x.first().cloned().unwrap_or_else(|| Sql::of("NULL"));
            match op {
                CumOp::Sum => sqlf!("sum(", x0, ")"),
                CumOp::Prod => sqlf!("product(", x0, ")"),
                CumOp::Max => sqlf!("max(", x0, ")"),
                CumOp::Min => sqlf!("min(", x0, ")"),
                CumOp::Ret => sqlf!("product(1 + ", x0, ") - 1"),
                CumOp::Ewm(_) => match decay {
                    Some(dp) => sqlf!(
                        "sum(",
                        x0.clone(),
                        " * pow(",
                        dp,
                        ", f.k)) / sum(CASE WHEN ",
                        x0,
                        " IS NOT NULL THEN pow(",
                        dp,
                        ", f.k) END)"
                    ),
                    None => Sql::of("NULL"),
                },
            }
        };
        self.agg_node(fr, key, &child, &agg, &[x], Sql::new())
    }

    fn lag(&mut self, fr: &Frame, arg: &TExpr, n: i64, own_cut: bool) -> QResult<Val> {
        let child = self.steps_frame(fr, "lag", Some(n), own_cut);
        let x = self.eval(&child, arg)?;
        let key = format!("lag|{}.{}|{n}|{own_cut}|{:032x}", fr.id, fr.sc, arg.h);
        let joins = self.joins(&x.deps);
        let body = sqlf!(
            "SELECT f.pk AS fk, ",
            x.sql.clone(),
            " AS v FROM f",
            child.id,
            " f",
            joins
        );
        let id = self.node(key, &mut |_, _| Ok(body.clone()))?;
        Ok(Val {
            sql: sqlf!("n", id, ".v"),
            deps: vec![id],
            q: Vec::new(),
        })
    }

    fn fill_generic(&mut self, fr: &Frame, arg: &TExpr, steps: u32) -> QResult<Val> {
        let child = self.steps_frame(fr, "fill", Some(i64::from(steps)), true);
        let x0 = self.eval(&child, arg)?;
        // Used three times below: share it (linear SQL).
        let x = self.shared(&child, arg, x0)?;
        let key = format!("fill|{}.{}|{steps}|{:032x}", fr.id, fr.sc, arg.h);
        let joins = self.joins(&x.deps);
        let xs = x.sql.clone();
        let body = sqlf!(
            "SELECT f.pk AS fk, arg_min(",
            xs.clone(),
            ", f.k) FILTER (WHERE ",
            xs.clone(),
            " IS NOT NULL) AS v, CASE WHEN min(f.k) FILTER (WHERE ",
            xs,
            " IS NOT NULL) > 0 THEN ['filled'] END AS q FROM f",
            child.id,
            " f",
            joins,
            " GROUP BY f.pk"
        );
        let id = self.node(key, &mut |_, _| Ok(body.clone()))?;
        Ok(Val {
            sql: sqlf!("n", id, ".v"),
            deps: vec![id],
            q: vec![sqlf!("n", id, ".q")],
        })
    }

    /// Cross-sectional operator. In a frame whose observation date `t` can differ from the
    /// evaluation date `d` (windows, lags, fills), the cross-section is the query universe's
    /// membership valid at each `t`, as known by the frame's cut-off (§4.6.4, A1-r2): the
    /// universe is re-evaluated at the frame's distinct `(t, cut)` anchors, the operator runs
    /// over that membership, and the result is mapped back to the frame's rows.
    fn xs(&mut self, fr: &Frame, op: XsOp, args: &[TExpr], by: &[TExpr]) -> QResult<Val> {
        if !fr.anchored {
            return self.xs_flat(fr, op, args, by);
        }
        let key = format!("xsmap|{}.{}|{op:?}|{}|{}", fr.id, fr.sc, ids(args), ids(by));
        if let Some(id) = self.cache.get(&key) {
            return Ok(Val {
                sql: sqlf!("n", *id, ".v"),
                deps: vec![*id],
                q: Vec::new(),
            });
        }
        let a = self.anchors(fr);
        let q = self.q;
        let u = self.universe_in(&q.universe, a)?;
        let carrier = q.universe.carrier().map(|_| u);
        let xkey = format!("xsframe|{a}");
        let xid = match self.cache.get(&xkey) {
            Some(id) => *id,
            None => {
                let id = self.id();
                self.push_cte(
                    sqlf!("f", id),
                    sqlf!(
                        "SELECT row_number() OVER (ORDER BY u.d, u.cut, u.figi) AS fk, 0 AS pk, u.d, u.figi, 0 AS ps, u.d AS t, r.tts, r.cut, 0 AS k\n  FROM u",
                        u,
                        " u JOIN a",
                        a,
                        " r ON r.d = u.d AND r.cut = u.cut"
                    ),
                );
                self.cache.insert(xkey, id);
                id
            }
        };
        let xframe = Frame {
            id: xid,
            sc: fr.sc,
            carrier,
            anchored: false,
        };
        let inner = self.xs_flat(&xframe, op, args, by)?;
        let Some(nid) = inner.deps.first().copied() else {
            return Ok(inner);
        };
        let body = sqlf!(
            "SELECT f.fk, x.v FROM f",
            fr.id,
            " f LEFT JOIN (SELECT g.t, g.cut, g.figi, n.v FROM f",
            xid,
            " g JOIN n",
            nid,
            " n ON n.fk = g.fk) x ON x.t = f.t AND x.cut = f.cut AND x.figi = f.figi"
        );
        let id = self.node(key, &mut |_, _| Ok(body.clone()))?;
        Ok(Val {
            sql: sqlf!("n", id, ".v"),
            deps: vec![id],
            q: Vec::new(),
        })
    }

    fn xs_flat(&mut self, fr: &Frame, op: XsOp, args: &[TExpr], by: &[TExpr]) -> QResult<Val> {
        let mut deps_v = Val::default();
        let mut cols: Vec<Sql> = Vec::new();
        for (i, a) in args.iter().enumerate() {
            let v = self.eval(fr, a)?;
            cols.push(sqlf!(v.sql.clone(), " AS x", i));
            deps_v.merge(&v);
        }
        let mut part = Sql::of("PARTITION BY a.d, a.t, a.ps, a.cut");
        for (i, b) in by.iter().enumerate() {
            let v = self.eval(fr, b)?;
            cols.push(sqlf!(v.sql.clone(), " AS b", i));
            part.a(&sqlf!(", a.b", i));
            deps_v.merge(&v);
        }
        let joins = self.joins(&deps_v.deps);
        let p = part;
        let w = |e: &'static str| sqlf!(e, " OVER (", p.clone(), ")");
        let expr: Sql = match op {
            XsOp::Rank => sqlf!(
                "CASE WHEN a.x0 IS NULL THEN NULL ELSE rank() OVER (",
                p.clone(),
                " ORDER BY a.x0) + (count(*) OVER (",
                p.clone(),
                ", a.x0) - 1) / 2.0 END"
            ),
            XsOp::PctRank => sqlf!(
                "CASE WHEN a.x0 IS NULL THEN NULL ELSE (rank() OVER (",
                p.clone(),
                " ORDER BY a.x0) + (count(*) OVER (",
                p.clone(),
                ", a.x0) - 1) / 2.0) / count(a.x0) OVER (",
                p.clone(),
                ") END"
            ),
            XsOp::Zscore => sqlf!("(a.x0 - ", w("avg(a.x0)"), ") / ", w("stddev_samp(a.x0)")),
            XsOp::Demean => sqlf!("a.x0 - ", w("avg(a.x0)")),
            XsOp::Neutralize => sqlf!("a.x0 - ", w("avg(a.x0)")),
            XsOp::Winsorize(pv) => {
                let lo = self.params.float("winsor_lo", pv);
                let hi = self.params.float("winsor_hi", 1.0 - pv);
                sqlf!(
                    "least(greatest(a.x0, quantile_cont(a.x0, ",
                    lo,
                    ") OVER (",
                    p.clone(),
                    ")), quantile_cont(a.x0, ",
                    hi,
                    ") OVER (",
                    p.clone(),
                    "))"
                )
            }
            XsOp::Bucket(n) => {
                let mut s = Sql::of("CASE WHEN a.x0 IS NULL THEN NULL ELSE 1");
                for k in 1..n {
                    let qk = self.params.float("bucket_edge", k as f64 / n as f64);
                    s.a(&sqlf!(
                        " + CASE WHEN a.x0 > quantile_cont(a.x0, ",
                        qk,
                        ") OVER (",
                        p.clone(),
                        ") THEN 1 ELSE 0 END"
                    ));
                }
                s.s(" END");
                s
            }
            XsOp::Top(n) | XsOp::Bottom(n) => {
                let np = self.params.int("top_n", n);
                let dir = if matches!(op, XsOp::Top(_)) {
                    " DESC"
                } else {
                    " ASC"
                };
                sqlf!(
                    "CASE WHEN a.x0 IS NULL THEN NULL ELSE row_number() OVER (",
                    p.clone(),
                    " ORDER BY a.x0",
                    dir,
                    " NULLS LAST, a.figi) <= ",
                    np,
                    " END"
                )
            }
            XsOp::Avg => w("avg(a.x0)"),
            XsOp::Sum => w("sum(a.x0)"),
            XsOp::Median => w("median(a.x0)"),
            XsOp::Min => w("min(a.x0)"),
            XsOp::Max => w("max(a.x0)"),
            XsOp::Std => w("stddev_samp(a.x0)"),
            XsOp::Var => w("var_samp(a.x0)"),
            XsOp::Skew => w("skewness(a.x0)"),
            XsOp::Kurt => w("kurtosis(a.x0)"),
            XsOp::Count => w("count(a.x0)"),
            XsOp::Quantile(qv) => {
                let qp = self.params.float("quantile", qv);
                sqlf!("quantile_cont(a.x0, ", qp, ") OVER (", p.clone(), ")")
            }
            XsOp::Wavg => sqlf!(
                "sum(CASE WHEN a.x0 IS NOT NULL AND a.x1 IS NOT NULL THEN a.x0 * a.x1 END) OVER (",
                p.clone(),
                ") / sum(CASE WHEN a.x0 IS NOT NULL AND a.x1 IS NOT NULL THEN a.x1 END) OVER (",
                p.clone(),
                ")"
            ),
            XsOp::Corr => w("corr(a.x0, a.x1)"),
            XsOp::Cov => w("covar_samp(a.x0, a.x1)"),
        };
        let key = format!("xs|{}.{}|{op:?}|{}|{}", fr.id, fr.sc, ids(args), ids(by));
        let body = sqlf!(
            "SELECT a.fk, ",
            expr,
            " AS v\n  FROM (SELECT f.fk, f.d, f.t, f.ps, f.cut, f.figi, ",
            Sql::join(&cols, ", "),
            " FROM f",
            fr.id,
            " f",
            joins,
            ") a"
        );
        let id = self.node(key, &mut |_, _| Ok(body.clone()))?;
        Ok(Val {
            sql: sqlf!("n", id, ".v"),
            deps: vec![id],
            q: Vec::new(),
        })
    }

    // ---- fields ------------------------------------------------------------------------

    fn field(&mut self, fr: &Frame, f: &FieldNode) -> QResult<Val> {
        let id = self.field_chain(fr, f)?;
        let col = f.meta.map_or("v", meta_col);
        let mut sql = sqlf!("n", id, ".", col);
        if let Some((lo, hi)) = f.mask {
            let (a, b) = (
                self.params.date("mask_from", lo),
                self.params.date("mask_to", hi),
            );
            sql = sqlf!(
                "CASE WHEN f.t BETWEEN ",
                a,
                " AND ",
                b,
                " THEN ",
                sql,
                " END"
            );
        }
        if fr.id == self.root_frame_id() && f.spec_is_multi() {
            self.multi_node.get_or_insert(id);
        }
        Ok(Val {
            sql,
            deps: vec![id],
            q: vec![sqlf!("n", id, ".q")],
        })
    }

    fn root_frame_id(&self) -> usize {
        self.cache.get("root").copied().unwrap_or(0)
    }

    /// leaf → fx → fill; returns the node id exposing all leaf columns.
    fn field_chain(&mut self, fr: &Frame, f: &FieldNode) -> QResult<usize> {
        if let Some(n) = f.fill {
            let key = format!("ffill|{}.{}|{}|{n}", fr.id, fr.sc, f.leaf_key());
            if let Some(id) = self.cache.get(&key) {
                return Ok(*id);
            }
            let child = self.steps_frame(fr, "fill", Some(i64::from(n)), true);
            let inner = FieldNode {
                fill: None,
                ..f.clone()
            };
            let x = self.field_chain(&child, &inner)?;
            let mut cols = Sql::new();
            for c in ["v", "dt", "ka", "pe", "vi", "cu", "fy", "fp"] {
                cols.a(&sqlf!(
                    ", arg_min(n",
                    x,
                    ".",
                    c,
                    ", f.k) FILTER (WHERE n",
                    x,
                    ".v IS NOT NULL) AS ",
                    c
                ));
            }
            let body = sqlf!(
                "SELECT f.pk AS fk",
                cols,
                ", list_concat(coalesce(arg_min(n",
                x,
                ".q, f.k) FILTER (WHERE n",
                x,
                ".v IS NOT NULL), []), CASE WHEN min(f.k) FILTER (WHERE n",
                x,
                ".v IS NOT NULL) > 0 THEN ['filled'] ELSE [] END) AS q FROM f",
                child.id,
                " f LEFT JOIN n",
                x,
                " ON n",
                x,
                ".fk = f.fk GROUP BY f.pk"
            );
            return self.node(key, &mut |_, _| Ok(body.clone()));
        }
        if let Some(to) = &f.fx_to {
            let key = format!("fx|{}.{}|{}", fr.id, fr.sc, f.leaf_key());
            if let Some(id) = self.cache.get(&key) {
                return Ok(*id);
            }
            let inner = FieldNode {
                fx_to: None,
                ..f.clone()
            };
            let x = self.leaf(fr, &inner)?;
            let tp = self.params.text("currency", to);
            let direct = self.fx_lookup(sqlf!("l.cu || ", tp), "coalesce(l.dt, f.t)");
            let inverse = self.fx_lookup(sqlf!(tp, " || l.cu"), "coalesce(l.dt, f.t)");
            let body = sqlf!(
                "SELECT f.fk, CASE WHEN l.v IS NULL THEN NULL WHEN l.cu = ",
                tp,
                " THEN l.v ELSE l.v * coalesce(d.r, 1.0 / i.r) END AS v, l.dt, l.ka, l.pe, l.vi, ",
                tp,
                " AS cu, l.fy, l.fp, l.q\n  FROM f",
                fr.id,
                " f LEFT JOIN n",
                x,
                " l ON l.fk = f.fk\n  LEFT JOIN LATERAL ",
                direct,
                " d ON TRUE\n  LEFT JOIN LATERAL ",
                inverse,
                " i ON TRUE"
            );
            self.pit_notes.push("currency conversion: fx.close at the value's own date, as known by the same cut-off".to_owned());
            return self.node(key, &mut |_, _| Ok(body.clone()));
        }
        self.leaf(fr, f)
    }

    fn odi(&mut self, fr: &Frame) -> QResult<Option<usize>> {
        if !self.probe.has(DatasetId::EntityMap) {
            return Ok(None);
        }
        let Some(def) = crate::catalog::field("ref.open_data_id") else {
            return Ok(None);
        };
        let n = FieldNode {
            def,
            spec: LeafSpec::Ref {
                col: "open_data_id",
            },
            meta: None,
            fx_to: None,
            fill: None,
            mask: None,
        };
        Ok(Some(self.leaf(fr, &n)?))
    }

    fn entity(&self, alias: &'static str, odi: Option<usize>, has_figi: bool) -> Sql {
        match (odi, has_figi) {
            (Some(o), true) => sqlf!(
                "(",
                alias,
                ".open_data_id = n",
                o,
                ".v OR (",
                alias,
                ".open_data_id IS NULL AND ",
                alias,
                ".figi = f.figi))"
            ),
            (Some(o), false) => sqlf!(alias, ".open_data_id = n", o, ".v"),
            (None, _) => sqlf!(alias, ".figi = f.figi"),
        }
    }

    fn em_currency(&mut self) -> Sql {
        if !self.probe.has(DatasetId::EntityMap) {
            return Sql::of("CAST(NULL AS VARCHAR)");
        }
        self.ds_em();
        let cm = self.record(
            "instrument currency",
            "ds_em",
            "lookup",
            Sql::of("m.known_at <= f.cut"),
        );
        // §4.7 validity intervals: the governing row first, then its valid_to.
        sqlf!(
            "(SELECT g.currency FROM (SELECT y.currency, y.valid_to FROM (SELECT m.currency, m.valid_from, m.valid_to, row_number() OVER (PARTITION BY m.valid_from ORDER BY m.known_at DESC) AS rn FROM ds_em m WHERE m.figi = f.figi AND ",
            cm,
            " AND m.valid_from <= f.t) y WHERE y.rn = 1 ORDER BY y.valid_from DESC LIMIT 1) g WHERE g.valid_to IS NULL OR g.valid_to > f.t)"
        )
    }

    fn needs_currency(&self, f: &FieldNode) -> bool {
        // Currency meta or conversion requested anywhere for this field id.
        let id = f.def.id.as_str();
        let mut found = false;
        let mut visit = |e: &TExpr| {
            e.walk(&mut |x| {
                if let Node::Field(g) = &x.node {
                    if g.def.id == id && (g.meta == Some(MetaKind::Currency) || g.fx_to.is_some()) {
                        found = true;
                    }
                }
            });
        };
        for it in self.q.items.iter().chain(self.q.keys.iter()) {
            visit(&it.expr);
        }
        if let Some(w) = &self.q.where_pred {
            visit(w);
        }
        walk_universe(&self.q.universe, &mut |u| {
            if let TUniverse::Screen { pred, .. } = u {
                visit(pred);
            }
        });
        found
    }

    fn leaf(&mut self, fr: &Frame, f: &FieldNode) -> QResult<usize> {
        let key = format!("leaf|{}|{}", fr.id, f.leaf_key());
        if let Some(id) = self.cache.get(&key) {
            return Ok(*id);
        }
        const NULLS: &str = "CAST(NULL AS DATE) AS pe, CAST(NULL AS VARCHAR) AS vi, ";
        let mut pre = Sql::new();
        let (sub, cols): (Sql, Sql) = match &f.spec {
            LeafSpec::Px { col } => {
                self.ds_bars();
                let cb = self.record(
                    "px leaf",
                    "ds_bars",
                    "lookup",
                    Sql::of("b.known_at_ns <= f.cut"),
                );
                let cu = if self.needs_currency(f) {
                    self.em_currency()
                } else {
                    Sql::of("CAST(NULL AS VARCHAR)")
                };
                let val = if *col == "volume" {
                    match self.split_factor() {
                        Some(sf) => sqlf!("b.volume / ", sf),
                        None => Sql::of("b.volume"),
                    }
                } else {
                    match self.factor("f.t", None) {
                        Some(pf) => sqlf!("b.", *col, " * ", pf),
                        None => sqlf!("b.", *col),
                    }
                };
                (
                    sqlf!(
                        "SELECT ", val, " AS v, b.day AS dt, b.known_at_ns AS ka, ", NULLS, cu,
                        " AS cu, CAST(NULL AS BIGINT) AS fy, CAST(NULL AS VARCHAR) AS fp, CAST(NULL AS VARCHAR[]) AS q FROM ds_bars b WHERE b.figi = f.figi AND b.day = f.t AND ", cb,
                        " ORDER BY b.timestamp_ns DESC, b.known_at_ns DESC LIMIT 1"
                    ),
                    Sql::of("s.v, s.dt, s.ka, s.pe, s.vi, s.cu, s.fy, s.fp, s.q"),
                )
            }
            LeafSpec::Turnover => {
                self.ds_bars();
                let cb = self.record(
                    "turnover leaf",
                    "ds_bars",
                    "lookup",
                    Sql::of("b.known_at_ns <= f.cut"),
                );
                let cu = if self.needs_currency(f) {
                    self.em_currency()
                } else {
                    Sql::of("CAST(NULL AS VARCHAR)")
                };
                (
                    sqlf!(
                        "SELECT b.close * b.volume AS v, b.day AS dt, b.known_at_ns AS ka, ", NULLS, cu,
                        " AS cu, CAST(NULL AS BIGINT) AS fy, CAST(NULL AS VARCHAR) AS fp, CAST(NULL AS VARCHAR[]) AS q FROM ds_bars b WHERE b.figi = f.figi AND b.day = f.t AND ", cb,
                        " ORDER BY b.timestamp_ns DESC, b.known_at_ns DESC LIMIT 1"
                    ),
                    Sql::of("s.v, s.dt, s.ka, s.pe, s.vi, s.cu, s.fy, s.fp, s.q"),
                )
            }
            LeafSpec::PxReturn => {
                self.ds_bars();
                let cc = self.record(
                    "return leaf (bar)",
                    "ds_bars",
                    "lookup",
                    Sql::of("b.known_at_ns <= f.cut"),
                );
                let cpv = self.record(
                    "return leaf (previous bar)",
                    "ds_bars",
                    "lookup",
                    Sql::of("b.known_at_ns <= f.cut"),
                );
                let ratio = match self.factor("p.day", Some("f.t")) {
                    Some(fac) => sqlf!("c.close / (p.close * ", fac, ") - 1"),
                    None => Sql::of("c.close / p.close - 1"),
                };
                (
                    sqlf!(
                        "SELECT ", ratio, " AS v, c.day AS dt, c.known_at_ns AS ka, ", NULLS,
                        "CAST(NULL AS VARCHAR) AS cu, CAST(NULL AS BIGINT) AS fy, CAST(NULL AS VARCHAR) AS fp, CAST(NULL AS VARCHAR[]) AS q FROM (SELECT b.timestamp_ns, b.day, b.close, b.known_at_ns FROM ds_bars b WHERE b.figi = f.figi AND b.day = f.t AND ", cc,
                        " ORDER BY b.timestamp_ns DESC, b.known_at_ns DESC LIMIT 1) c JOIN LATERAL (SELECT b.day, b.close FROM ds_bars b WHERE b.figi = f.figi AND b.timestamp_ns < c.timestamp_ns AND ", cpv,
                        " ORDER BY b.timestamp_ns DESC, b.known_at_ns DESC LIMIT 1) p ON TRUE"
                    ),
                    Sql::of("s.v, s.dt, s.ka, s.pe, s.vi, s.cu, s.fy, s.fp, s.q"),
                )
            }
            LeafSpec::CaCash | LeafSpec::CaSplit => {
                self.ds_ca();
                let ce = self.record(
                    "corporate-action leaf",
                    "ds_ca",
                    "lookup",
                    Sql::of("e.known_at <= f.cut"),
                );
                let (v, kinds, cu) = if matches!(f.spec, LeafSpec::CaCash) {
                    (
                        "sum(e.cash_amount)",
                        "('dividend', 'jcp')",
                        "min(e.currency)",
                    )
                } else {
                    (
                        "product(e.rn / e.rd)",
                        "('split', 'reverse_split', 'bonus')",
                        "CAST(NULL AS VARCHAR)",
                    )
                };
                (
                    sqlf!(
                        "SELECT ", v, " AS v, min(e.ex_date) AS dt, max(e.known_at) AS ka, ", NULLS, cu,
                        " AS cu, CAST(NULL AS BIGINT) AS fy, CAST(NULL AS VARCHAR) AS fp, CAST(NULL AS VARCHAR[]) AS q FROM ds_ca e WHERE e.figi = f.figi AND e.ex_date = f.t AND e.kind IN ", kinds,
                        " AND ", ce, " AND e.ex_ns <= f.cut"
                    ),
                    Sql::of("s.v, s.dt, s.ka, s.pe, s.vi, s.cu, s.fy, s.fp, s.q"),
                )
            }
            LeafSpec::Macro { series, prelim } => {
                let sx = self.params.text("series_id", series);
                self.simple_ds(
                    "ds_macro",
                    DatasetId::MacroPitVintages,
                    "x.series_id, x.observation_date, x.known_at, x.realtime_end, x.vintage_id, x.value, x.is_preliminary",
                    "known_at",
                    Sql::new(),
                );
                let cm = self.record(
                    "macro leaf",
                    "ds_macro",
                    "lookup",
                    Sql::of("m.known_at <= f.cut"),
                );
                let pre_f = if *prelim {
                    ""
                } else {
                    " AND NOT m.is_preliminary"
                };
                (
                    sqlf!(
                        "SELECT m.value AS v, m.observation_date AS dt, m.known_at AS ka, CAST(NULL AS DATE) AS pe, m.vintage_id AS vi, CAST(NULL AS VARCHAR) AS cu, CAST(NULL AS BIGINT) AS fy, CAST(NULL AS VARCHAR) AS fp, CAST(NULL AS VARCHAR[]) AS q FROM ds_macro m WHERE m.series_id = ",
                        sx, " AND ", cm, " AND (m.realtime_end IS NULL OR m.realtime_end > f.cut)", pre_f,
                        " AND m.observation_date <= f.t ORDER BY m.observation_date DESC, m.known_at DESC, m.vintage_id DESC LIMIT 1"
                    ),
                    Sql::of("s.v, s.dt, s.ka, s.pe, s.vi, s.cu, s.fy, s.fp, s.q"),
                )
            }
            LeafSpec::Ref { col } => {
                self.ds_em();
                let cm = self.record(
                    "reference leaf",
                    "ds_em",
                    "lookup",
                    Sql::of("m.known_at <= f.cut"),
                );
                // §4.7 validity intervals: the governing row first, then its valid_to.
                (
                    sqlf!(
                        "SELECT g.v, CAST(NULL AS DATE) AS dt, g.ka, ", NULLS,
                        "CAST(NULL AS VARCHAR) AS cu, CAST(NULL AS BIGINT) AS fy, CAST(NULL AS VARCHAR) AS fp, CAST(NULL AS VARCHAR[]) AS q FROM (SELECT y.", *col,
                        " AS v, y.known_at AS ka, y.valid_to FROM (SELECT m.",
                        *col,
                        ", m.known_at, m.valid_from, m.valid_to, row_number() OVER (PARTITION BY m.valid_from ORDER BY m.known_at DESC) AS rn FROM ds_em m WHERE m.figi = f.figi AND ", cm,
                        " AND m.valid_from <= f.t) y WHERE y.rn = 1 ORDER BY y.valid_from DESC LIMIT 1) g WHERE g.valid_to IS NULL OR g.valid_to > f.t"
                    ),
                    Sql::of("s.v, s.dt, s.ka, s.pe, s.vi, s.cu, s.fy, s.fp, s.q"),
                )
            }
            LeafSpec::Fx { pair } => {
                let pp = self.params.text("fx_pair", pair);
                let look = self.fx_lookup(sqlf!(pp), "f.t");
                (
                    sqlf!(
                        "SELECT x.r AS v, x.dt, x.ka, ", NULLS,
                        "CAST(NULL AS VARCHAR) AS cu, CAST(NULL AS BIGINT) AS fy, CAST(NULL AS VARCHAR) AS fp, CAST(NULL AS VARCHAR[]) AS q FROM ", look, " x"
                    ),
                    Sql::of("s.v, s.dt, s.ka, s.pe, s.vi, s.cu, s.fy, s.fp, s.q"),
                )
            }
            LeafSpec::Kpi { metric, any_review } => {
                let mp = self.params.text("kpi_metric", metric);
                let mx = self.params.text("kpi_metric", metric);
                self.simple_ds(
                    "ds_kpi",
                    DatasetId::ExtractedKpis,
                    "x.entity, x.metric, x.value, x.review_status, x.known_at",
                    "known_at",
                    sqlf!(" AND x.metric = ", mx),
                );
                let odi = self.odi(fr)?;
                if let Some(o) = odi {
                    pre.a(&sqlf!(" LEFT JOIN n", o, " ON n", o, ".fk = f.fk"));
                }
                let ent = match odi {
                    Some(o) => sqlf!("(k.entity = f.figi OR k.entity = n", o, ".v)"),
                    None => Sql::of("k.entity = f.figi"),
                };
                let ck = self.record(
                    "kpi leaf",
                    "ds_kpi",
                    "lookup",
                    Sql::of("k.known_at <= f.cut"),
                );
                let review = if *any_review {
                    ""
                } else {
                    " AND k.review_status = 'human_verified'"
                };
                (
                    sqlf!(
                        "SELECT k.value AS v, CAST(NULL AS DATE) AS dt, k.known_at AS ka, ", NULLS,
                        "CAST(NULL AS VARCHAR) AS cu, CAST(NULL AS BIGINT) AS fy, CAST(NULL AS VARCHAR) AS fp, CAST(NULL AS VARCHAR[]) AS q FROM ds_kpi k WHERE k.metric = ",
                        mp, " AND ", ent, " AND ", ck, review, " ORDER BY k.known_at DESC LIMIT 1"
                    ),
                    Sql::of("s.v, s.dt, s.ka, s.pe, s.vi, s.cu, s.fy, s.fp, s.q"),
                )
            }
            LeafSpec::Fund {
                metric,
                flow,
                period,
                sel,
                year_end,
            } => {
                return self.fund_leaf(fr, f, key, metric, *flow, *period, *sel, *year_end);
            }
            LeafSpec::Est {
                metric,
                stat,
                source,
                period,
                sel,
            } => {
                return self.est_leaf(fr, f, key, metric, stat, source, *period, *sel);
            }
            LeafSpec::EstHorizon { metric, stat } => {
                self.ds_est();
                let odi = self.odi(fr)?;
                if let Some(o) = odi {
                    pre.a(&sqlf!(" LEFT JOIN n", o, " ON n", o, ".fk = f.fk"));
                }
                let ent = self.entity("x", odi, true);
                let mp = self.params.text("metric", metric);
                let cx = self.record(
                    "estimate (horizon) leaf",
                    "ds_est",
                    "lookup",
                    Sql::of("x.known_at <= f.cut"),
                );
                (
                    sqlf!(
                        "SELECT CAST(x.", *stat, " AS DOUBLE) AS v, CAST(make_timestamp_ns(x.known_at) AS DATE) AS dt, x.known_at AS ka, CAST(NULL AS DATE) AS pe, x.vintage_id AS vi, x.currency AS cu, CAST(NULL AS BIGINT) AS fy, x.fiscal_period AS fp, CAST(NULL AS VARCHAR[]) AS q FROM ds_est x WHERE x.metric = ",
                        mp, " AND x.source = 'consensus' AND x.fiscal_period = 'NONE' AND ", ent,
                        " AND ", cx, " ORDER BY x.known_at DESC, x.vintage_id DESC LIMIT 1"
                    ),
                    Sql::of("s.v, s.dt, s.ka, s.pe, s.vi, s.cu, s.fy, s.fp, s.q"),
                )
            }
        };
        let body = sqlf!(
            "SELECT f.fk, ",
            cols,
            "\n  FROM f",
            fr.id,
            " f",
            pre,
            "\n  LEFT JOIN LATERAL (",
            sub,
            ") s ON TRUE"
        );
        self.node(key, &mut |_, _| Ok(body.clone()))
    }

    /// Visible fiscal periods (latest vintage per period, first filed by `tts`).
    fn fund_periods(
        &mut self,
        metric: &'static str,
        kind: &'static str,
        odi: Option<usize>,
    ) -> Sql {
        self.ds_fund();
        let has_figi = self.probe.has_column(DatasetId::FundamentalsPit, "figi");
        let ent = self.entity("x", odi, has_figi);
        let mp = self.params.text("metric", metric);
        let cx = self.record(
            "fundamental periods",
            "ds_fund",
            "lookup",
            Sql::of("x.known_at <= f.cut"),
        );
        sqlf!(
            "SELECT y.* FROM (SELECT x.value, x.period_end, x.known_at, x.vintage_id, x.currency, x.fiscal_year, x.fiscal_period, row_number() OVER (PARTITION BY x.fiscal_year, x.fiscal_period ORDER BY x.known_at DESC, x.vintage_id DESC) AS rn, min(x.known_at) OVER (PARTITION BY x.fiscal_year, x.fiscal_period) AS fka FROM ds_fund x WHERE x.metric = ",
            mp, " AND ", ent, " AND ", cx, " AND x.fiscal_period ", kind,
            ") y WHERE y.rn = 1 AND y.fka <= f.tts"
        )
    }

    fn offset_expr(&mut self, sel: PeriodSel) -> Sql {
        match sel {
            PeriodSel::Offset(k) => sqlf!(self.params.int("offset", k)),
            PeriodSel::OffsetRange(lo, _) => sqlf!("(", self.params.int("offset", lo), " + f.ps)"),
            _ => sqlf!(self.params.int("offset", 0)),
        }
    }

    /// `(fiscal_year expr, fiscal_period expr)` of a fiscal selection.
    fn fiscal_label(&mut self, sel: PeriodSel) -> Option<(Sql, Sql)> {
        match sel {
            PeriodSel::Fiscal(y, None) => Some((
                sqlf!(self.params.int("fiscal_year", i64::from(y))),
                Sql::of("'FY'"),
            )),
            PeriodSel::Fiscal(y, Some(q)) => {
                let fp = match q {
                    1 => "'Q1'",
                    2 => "'Q2'",
                    3 => "'Q3'",
                    _ => "'Q4'",
                };
                Some((
                    sqlf!(self.params.int("fiscal_year", i64::from(y))),
                    Sql::of(fp),
                ))
            }
            PeriodSel::FiscalRange((y, None), _) => Some((
                sqlf!(
                    "(",
                    self.params.int("fiscal_year", i64::from(y)),
                    " + f.ps)"
                ),
                Sql::of("'FY'"),
            )),
            PeriodSel::FiscalRange(lo @ (_, Some(_)), _) => {
                let o = self.params.int("fiscal_ordinal", fiscal_ordinal(lo));
                Some((
                    sqlf!("((", o, " + f.ps) // 4)"),
                    sqlf!("('Q' || CAST(((", o, " + f.ps) % 4) + 1 AS VARCHAR))"),
                ))
            }
            _ => None,
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn fund_leaf(
        &mut self,
        fr: &Frame,
        f: &FieldNode,
        key: String,
        metric: &'static str,
        flow: bool,
        period: FaPeriod,
        sel: PeriodSel,
        year_end: Option<(i8, i8)>,
    ) -> QResult<usize> {
        let odi = self.odi(fr)?;
        let odi_join = odi.map_or_else(Sql::new, |o| {
            sqlf!(" LEFT JOIN n", o, " ON n", o, ".fk = f.fk")
        });
        const COLS: &str = "s.v, s.dt, s.ka, s.pe, s.vi, s.cu, s.fy, s.fp, s.q";
        // Calendarised FY.
        if let Some((mm, dd)) = year_end {
            let q = self.fund_periods(metric, "IN ('Q1', 'Q2', 'Q3', 'Q4')", odi);
            let (m, d) = (
                self.params.int("year_end_month", i64::from(mm)),
                self.params.int("year_end_day", i64::from(dd)),
            );
            let y = match self.fiscal_label(sel) {
                Some((y, _)) => y,
                None => {
                    let off = self.offset_expr(sel);
                    sqlf!(
                        "(year(f.t) - CASE WHEN make_date(year(f.t), ",
                        m,
                        ", ",
                        d,
                        ") <= f.t THEN 0 ELSE 1 END + ",
                        off,
                        ")"
                    )
                }
            };
            let end = sqlf!(
                "make_date(CAST(",
                y.clone(),
                " AS BIGINT), ",
                m,
                ", ",
                d,
                ")"
            );
            let start = sqlf!(
                "make_date(CAST(",
                y.clone(),
                " - 1 AS BIGINT), ",
                m,
                ", ",
                d,
                ")"
            );
            let (v, need) = if flow {
                (
                    Sql::of("CASE WHEN count(*) = 4 THEN sum(z.value) END"),
                    " < 4",
                )
            } else {
                (Sql::of("arg_max(z.value, z.period_end)"), " = 0")
            };
            let sub = sqlf!(
                "SELECT ", v, " AS v, max(z.period_end) AS dt, max(z.known_at) AS ka, ", end.clone(),
                " AS pe, arg_max(z.vintage_id, z.period_end) AS vi, arg_max(z.currency, z.period_end) AS cu, CAST(", y,
                " AS BIGINT) AS fy, 'FY' AS fp, CASE WHEN count(*)", need, " THEN ['calendarize_insufficient'] END AS q FROM (", q,
                ") z WHERE z.period_end > ", start, " AND z.period_end <= ", end
            );
            let body = sqlf!(
                "SELECT f.fk, ",
                COLS,
                "\n  FROM f",
                fr.id,
                " f",
                odi_join,
                "\n  LEFT JOIN LATERAL (",
                sub,
                ") s ON TRUE"
            );
            self.pit_notes.push(format!("{}: calendarised fiscal years from quarters filed by eval_ts(t), latest vintage <= f.cut", f.def.id));
            return self.node(key, &mut |_, _| Ok(body.clone()));
        }
        if period == FaPeriod::LTM {
            // Quarter sum (flow) or latest quarter (stock), FY fallback with a quality flag.
            let qn = FieldNode {
                spec: LeafSpec::Fund {
                    metric,
                    flow,
                    period: FaPeriod::FQ,
                    sel,
                    year_end: None,
                },
                ..f.clone()
            };
            let qkey = format!("ltmq|{}|{}", fr.id, qn.leaf_key());
            let span_hi = if flow { Sql::of("4") } else { Sql::of("1") };
            let qid = match self.cache.get(&qkey).copied() {
                Some(id) => id,
                None => {
                    let periods = self.fund_periods(metric, "IN ('Q1', 'Q2', 'Q3', 'Q4')", odi);
                    let off = self.offset_expr(sel);
                    let agg = if flow {
                        Sql::of("sum(z.value)")
                    } else {
                        Sql::of("arg_max(z.value, z.period_end)")
                    };
                    let sub = sqlf!(
                        "SELECT ", agg, " AS v, count(*) AS n, max(z.period_end) AS dt, max(z.known_at) AS ka, max(z.period_end) AS pe, arg_max(z.vintage_id, z.period_end) AS vi, arg_max(z.currency, z.period_end) AS cu, arg_max(z.fiscal_year, z.period_end) AS fy, 'LTM' AS fp FROM (SELECT p.*, row_number() OVER (ORDER BY p.period_end DESC, p.fiscal_year DESC, p.fiscal_period DESC) AS rk FROM (",
                        periods, ") p) z WHERE z.rk BETWEEN 1 - ", off.clone(), " AND ", span_hi.clone(), " - ", off
                    );
                    let qbody = sqlf!(
                        "SELECT f.fk, s.v, s.n, s.dt, s.ka, s.pe, s.vi, s.cu, s.fy, s.fp
  FROM f",
                        fr.id,
                        " f",
                        odi_join.clone(),
                        "
  LEFT JOIN LATERAL (",
                        sub,
                        ") s ON TRUE"
                    );
                    self.node(qkey, &mut |_, _| Ok(qbody.clone()))?
                }
            };
            let fyn = FieldNode {
                spec: LeafSpec::Fund {
                    metric,
                    flow,
                    period: FaPeriod::FY,
                    sel,
                    year_end: None,
                },
                ..f.clone()
            };
            let fid = self.leaf(fr, &fyn)?;
            let mut cols = Sql::new();
            for c in ["v", "dt", "ka", "pe", "vi", "cu", "fy"] {
                cols.a(&sqlf!(
                    "CASE WHEN a.n = ",
                    span_hi.clone(),
                    " THEN a.",
                    c,
                    " ELSE b.",
                    c,
                    " END AS ",
                    c,
                    ", "
                ));
            }
            let body = sqlf!(
                "SELECT f.fk, ",
                cols,
                "'LTM' AS fp, CASE WHEN a.n = ",
                span_hi.clone(),
                " THEN NULL WHEN b.v IS NOT NULL THEN ['ltm_fy_fallback'] END AS q\n  FROM f",
                fr.id,
                " f LEFT JOIN n",
                qid,
                " a ON a.fk = f.fk LEFT JOIN n",
                fid,
                " b ON b.fk = f.fk"
            );
            self.pit_notes.push(format!("{}: LTM = last {} quarter(s) filed by eval_ts(t) (latest vintage <= f.cut); FY fallback flagged ltm_fy_fallback", f.def.id, if flow { 4 } else { 1 }));
            return self.node(key, &mut |_, _| Ok(body.clone()));
        }
        let kind = if period == FaPeriod::FY {
            "= 'FY'"
        } else {
            "IN ('Q1', 'Q2', 'Q3', 'Q4')"
        };
        let periods = self.fund_periods(metric, kind, odi);
        let (sub, label) = match self.fiscal_label(sel) {
            Some((y, fp)) => (
                sqlf!(
                    "SELECT p.value AS v, p.period_end AS dt, p.known_at AS ka, p.period_end AS pe, p.vintage_id AS vi, p.currency AS cu, p.fiscal_year AS fy, p.fiscal_period AS fp, CAST(NULL AS VARCHAR[]) AS q FROM (",
                    periods, ") p WHERE p.fiscal_year = ", y.clone(), " AND p.fiscal_period = ", fp.clone()
                ),
                Some((y, fp)),
            ),
            None => {
                let off = self.offset_expr(sel);
                (
                    sqlf!(
                        "SELECT z.value AS v, z.period_end AS dt, z.known_at AS ka, z.period_end AS pe, z.vintage_id AS vi, z.currency AS cu, z.fiscal_year AS fy, z.fiscal_period AS fp, CAST(NULL AS VARCHAR[]) AS q FROM (SELECT p.*, row_number() OVER (ORDER BY p.period_end DESC, p.fiscal_year DESC, p.fiscal_period DESC) AS rk FROM (",
                        periods, ") p) z WHERE z.rk = 1 - ", off
                    ),
                    None,
                )
            }
        };
        let cols = match label {
            Some((y, fp)) => sqlf!(
                "s.v, s.dt, s.ka, s.pe, s.vi, s.cu, coalesce(s.fy, CAST(",
                y,
                " AS BIGINT)) AS fy, coalesce(s.fp, ",
                fp,
                ") AS fp, CASE WHEN s.pe IS NULL THEN ['not_yet_reported'] END AS q"
            ),
            None => Sql::of(COLS),
        };
        let body = sqlf!(
            "SELECT f.fk, ",
            cols,
            "\n  FROM f",
            fr.id,
            " f",
            odi_join,
            "\n  LEFT JOIN LATERAL (",
            sub,
            ") s ON TRUE"
        );
        self.pit_notes.push(format!("{}: periods first filed by eval_ts(t), latest vintage per period with known_at <= f.cut", f.def.id));
        self.node(key, &mut |_, _| Ok(body.clone()))
    }

    #[allow(clippy::too_many_arguments)]
    fn est_leaf(
        &mut self,
        fr: &Frame,
        f: &FieldNode,
        key: String,
        metric: &'static str,
        stat: &'static str,
        source: &'static str,
        period: EstPeriod,
        sel: PeriodSel,
    ) -> QResult<usize> {
        if let EstPeriod::Blend(n) = period {
            let mk = |k: i64| FieldNode {
                spec: LeafSpec::Est {
                    metric,
                    stat,
                    source,
                    period: EstPeriod::FY,
                    sel: PeriodSel::Offset(k),
                },
                meta: None,
                fill: None,
                ..f.clone()
            };
            let a = self.leaf(fr, &mk(i64::from(n)))?;
            let b = self.leaf(fr, &mk(i64::from(n) + 1))?;
            let w = Sql::of("greatest(0.0, least(1.0, date_diff('day', f.t, a.pe) / 365.0))");
            let body = sqlf!(
                "SELECT f.fk, CASE WHEN a.v IS NULL OR b.v IS NULL THEN NULL ELSE ", w.clone(), " * a.v + (1 - ", w,
                ") * b.v END AS v, f.t AS dt, greatest(a.ka, b.ka) AS ka, a.pe, a.vi, a.cu, a.fy, 'BF' AS fp, list_concat(coalesce(a.q, []), CASE WHEN a.v IS NULL OR b.v IS NULL THEN ['blend_incomplete'] ELSE [] END) AS q\n  FROM f",
                fr.id, " f LEFT JOIN n", a, " a ON a.fk = f.fk LEFT JOIN n", b, " b ON b.fk = f.fk"
            );
            self.pit_notes.push(format!(
                "{}: blended forward period from FY{n} and FY{} snapshots known <= f.cut",
                f.def.id,
                n + 1
            ));
            return self.node(key, &mut |_, _| Ok(body.clone()));
        }
        self.ds_est();
        let odi = self.odi(fr)?;
        let odi_join = odi.map_or_else(Sql::new, |o| {
            sqlf!(" LEFT JOIN n", o, " ON n", o, ".fk = f.fk")
        });
        let ent = self.entity("x", odi, true);
        let mp = self.params.text("metric", metric);
        let kind = if period == EstPeriod::FY {
            "= 'FY'"
        } else {
            "IN ('Q1', 'Q2', 'Q3', 'Q4')"
        };
        let src = if source == "guidance" {
            "'guidance'"
        } else {
            "'consensus'"
        };
        // The entity's OpenDataId travels with each snapshot so the FY1 test below is a fixed
        // fragment that references no planner node, parameter or metric (§4.6.7, A1-r2).
        let odi_col = match odi {
            Some(o) => sqlf!("n", o, ".v"),
            None => Sql::of("CAST(NULL AS VARCHAR)"),
        };
        let cx = self.record(
            "estimate snapshots",
            "ds_est",
            "lookup",
            Sql::of("x.known_at <= f.cut"),
        );
        let snaps = sqlf!(
            "SELECT y.* FROM (SELECT x.*, ", odi_col, " AS odi, row_number() OVER (PARTITION BY x.fiscal_year, x.fiscal_period ORDER BY x.known_at DESC, x.vintage_id DESC) AS rn FROM ds_est x WHERE x.metric = ",
            mp, " AND x.source = ", src, " AND ", ent, " AND ", cx, " AND x.fiscal_period ", kind, ") y WHERE y.rn = 1"
        );
        let (sub, label) = match self.fiscal_label(sel) {
            Some((y, fp)) => (
                sqlf!(
                    "SELECT CAST(z.", stat, " AS DOUBLE) AS v, z.period_end AS dt, z.known_at AS ka, z.period_end AS pe, z.vintage_id AS vi, z.currency AS cu, z.fiscal_year AS fy, z.fiscal_period AS fp, CAST(NULL AS VARCHAR[]) AS q FROM (",
                    snaps, ") z WHERE z.fiscal_year = ", y.clone(), " AND z.fiscal_period = ", fp.clone()
                ),
                Some((y, fp)),
            ),
            None => {
                let (rule, flag) = if self.probe.has(DatasetId::FundamentalsPit) && odi.is_some() {
                    // FY1/FQ1: an actual "exists" when fundamentals_pit holds a row of ANY metric
                    // for the entity's OpenDataId and that period, known by the cut-off. Without
                    // an OpenDataId the period-end rule applies (flagged).
                    self.ds_fact();
                    // The recorded predicate is the one inside FY1_RULE (same macro).
                    self.record(
                        "FY1 actual-exists test",
                        "ds_fact",
                        "lookup",
                        Sql::of(fy1_cut!()),
                    );
                    (
                        Sql::of(FY1_RULE),
                        Sql::of("CASE WHEN z.odi IS NULL THEN ['fy1_period_end_rule'] END"),
                    )
                } else {
                    (Sql::of("w.period_end >= f.t"), Sql::of("['fy1_period_end_rule']"))
                };
                let off = self.offset_expr(sel);
                (
                    sqlf!(
                        "SELECT CAST(z.", stat, " AS DOUBLE) AS v, z.period_end AS dt, z.known_at AS ka, z.period_end AS pe, z.vintage_id AS vi, z.currency AS cu, z.fiscal_year AS fy, z.fiscal_period AS fp, ", flag,
                        " AS q FROM (SELECT w.*, row_number() OVER (ORDER BY w.period_end, w.fiscal_year, w.fiscal_period) AS rk FROM (", snaps, ") w WHERE ", rule, ") z WHERE z.rk = ", off
                    ),
                    None,
                )
            }
        };
        let cols = match label {
            Some((y, fp)) => sqlf!(
                "s.v, s.dt, s.ka, s.pe, s.vi, s.cu, coalesce(s.fy, CAST(",
                y,
                " AS BIGINT)) AS fy, coalesce(s.fp, ",
                fp,
                ") AS fp, CASE WHEN s.ka IS NULL THEN ['not_yet_reported'] END AS q"
            ),
            None => Sql::of("s.v, s.dt, s.ka, s.pe, s.vi, s.cu, s.fy, s.fp, s.q"),
        };
        let body = sqlf!(
            "SELECT f.fk, ",
            cols,
            "\n  FROM f",
            fr.id,
            " f",
            odi_join,
            "\n  LEFT JOIN LATERAL (",
            sub,
            ") s ON TRUE"
        );
        self.pit_notes.push(format!("{}: latest snapshot per period with known_at <= f.cut; FY1 excludes periods for which fundamentals_pit holds an actual of any metric known by the cut-off", f.def.id));
        self.node(key, &mut |_, _| Ok(body.clone()))
    }

    // ---- final query -------------------------------------------------------------------

    fn build(&mut self) -> QResult<Sql> {
        let q = self.q;
        let top = self.universe(&q.universe)?;
        let carrier = self.q.universe.carrier().map(|_| top);
        // Root frame.
        let rid = self.id();
        let mcols = {
            let mut s = Sql::new();
            for c in self.output_cals() {
                s.a(&sqlf!(", r.m", c));
            }
            s
        };
        let (ps_col, ps_join, ps_order) = match &self.q.multi {
            Some(m) => {
                let n = self.params.int("period_count", m.sel.count());
                (
                    Sql::of("s.ps"),
                    sqlf!(" CROSS JOIN range(0, ", n, ") AS s(ps)"),
                    Sql::of(", s.ps"),
                )
            }
            None => (Sql::of("0"), Sql::new(), Sql::new()),
        };
        self.push_cte(
            sqlf!("f", rid),
            sqlf!(
                "SELECT row_number() OVER (ORDER BY u.d, u.figi",
                ps_order,
                ") AS fk, 0 AS pk, u.d, u.figi, ",
                ps_col,
                " AS ps, u.d AS t, r.tts, r.cut, 0 AS k",
                mcols,
                "\n  FROM u",
                top,
                " u JOIN sq_rd r ON r.d = u.d AND r.cut = u.cut",
                ps_join
            ),
        );
        let root = Frame {
            id: rid,
            sc: 1,
            carrier,
            anchored: false,
        };
        // `where` → filtered frame.
        let frame = match &self.q.where_pred {
            None => root,
            Some(w) => {
                let v = self.eval(&root, w)?;
                let joins = self.joins(&v.deps);
                let fid = self.id();
                self.push_cte(
                    sqlf!("f", fid),
                    sqlf!(
                        "SELECT f.* FROM f",
                        rid,
                        " f",
                        joins,
                        "\n  WHERE coalesce(",
                        v.sql,
                        ", false)"
                    ),
                );
                Frame {
                    id: fid,
                    sc: 1,
                    carrier,
                    anchored: false,
                }
            }
        };
        self.cache.insert("root".to_owned(), frame.id);
        if self.q.keys.is_empty() {
            self.final_ungrouped(&frame, carrier)
        } else {
            self.final_grouped(&frame)
        }
    }

    fn item_frame(&self, fr: &Frame, it: &TItem) -> Frame {
        Frame { sc: it.cal, ..*fr }
    }

    fn quality(qs: &[Sql]) -> Sql {
        if qs.is_empty() {
            return Sql::of("CAST(NULL AS VARCHAR)");
        }
        let items: Vec<Sql> = qs
            .iter()
            .map(|q| sqlf!("coalesce(", q.clone(), ", [])"))
            .collect();
        sqlf!(
            "nullif(array_to_string(list_sort(list_distinct(flatten([",
            Sql::join(&items, ", "),
            "]))), ','), '')"
        )
    }

    fn out_value(&self, it: &TItem, v: Sql) -> Sql {
        let v = if it.expr.ty == Ty::Ts {
            sqlf!("make_timestamp_ns(", v, ")")
        } else {
            v
        };
        if self.output_cals().len() > 1 {
            sqlf!("CASE WHEN f.m", it.cal, " THEN ", v, " END")
        } else {
            v
        }
    }

    fn date_col(&self, alias: &'static str) -> Sql {
        if self.q.options.date_as_timestamp {
            sqlf!("make_timestamp_ns(", alias, ".tts)")
        } else {
            sqlf!(alias, ".d")
        }
    }

    fn final_ungrouped(&mut self, fr: &Frame, carrier: Option<usize>) -> QResult<Sql> {
        let mut all = Val::default();
        let mut cols: Vec<Sql> = vec![self.date_col("f"), Sql::of("f.figi")];
        let mut item_sql: Vec<Sql> = Vec::new();
        let weight = matches!(
            self.q.universe.carrier(),
            Some(super::ir::Carrier::Holdings | super::ir::Carrier::Portfolio)
        );
        if weight {
            if let Some(u) = carrier {
                cols.push(sqlf!(
                    "(SELECT w.weight FROM u",
                    u,
                    " w WHERE w.d = f.d AND w.cut = f.cut AND w.figi = f.figi LIMIT 1)"
                ));
            }
        }
        let n_keys_before_multi = cols.len();
        let items = self.q.items.clone();
        for it in &items {
            let ifr = self.item_frame(fr, it);
            let v = self.eval(&ifr, &it.expr)?;
            item_sql.push(self.out_value(it, v.sql.clone()));
            all.merge(&v);
        }
        if self.q.multi.is_some() {
            if let Some(m) = self.multi_node {
                cols.push(sqlf!("n", m, ".fy"));
                cols.push(sqlf!("n", m, ".fp"));
                cols.push(sqlf!("n", m, ".pe"));
                if !all.deps.contains(&m) {
                    all.deps.push(m);
                }
            } else {
                cols.push(Sql::of("CAST(NULL AS BIGINT)"));
                cols.push(Sql::of("CAST(NULL AS VARCHAR)"));
                cols.push(Sql::of("CAST(NULL AS DATE)"));
            }
        }
        let _ = n_keys_before_multi;
        let first_item = cols.len();
        cols.extend(item_sql.iter().cloned());
        cols.push(Self::quality(&all.q));
        // order
        let order = match &self.q.order {
            None => None,
            Some((o, desc)) => {
                let v = match &o.node {
                    Node::ItemRef(i) => {
                        Val::of(item_sql.get(*i).cloned().unwrap_or_else(|| Sql::of("NULL")))
                    }
                    _ => self.eval(fr, o)?,
                };
                all.merge(&v);
                Some((v.sql, *desc))
            }
        };
        let joins = self.joins(&all.deps);
        let mut res = Sql::of("SELECT ");
        for (i, c) in cols.iter().enumerate() {
            if i > 0 {
                res.s(", ");
            }
            res.a(c).s(" AS c").u(i);
        }
        res.s(", f.d AS h_d, f.figi AS h_id, f.ps AS h_ps");
        if let Some((o, _)) = &order {
            res.a(&sqlf!(", ", o.clone(), " AS h_o"));
        }
        res.a(&sqlf!("\n  FROM f", fr.id, " f", joins));
        if let Some(l) = self.q.limit {
            let lp = self.params.int("limit", limit_param(l)?);
            let ord = match &order {
                Some((o, desc)) => sqlf!(
                    o.clone(),
                    if *desc { " DESC" } else { " ASC" },
                    " NULLS LAST, f.figi, f.ps"
                ),
                None => Sql::of("f.figi, f.ps"),
            };
            res.a(&sqlf!(
                "\n  QUALIFY row_number() OVER (PARTITION BY f.d ORDER BY ",
                ord,
                ") <= ",
                lp
            ));
        }
        self.push_cte(Sql::of("res"), res);
        let n_items = item_sql.len();
        Ok(self.final_select(
            cols.len(),
            first_item,
            n_items,
            order.map(|(_, d)| d),
            false,
        ))
    }

    fn final_select(
        &self,
        ncols: usize,
        first_item: usize,
        n_items: usize,
        order: Option<bool>,
        grouped: bool,
    ) -> Sql {
        let mut s = Sql::of("SELECT ");
        for i in 0..ncols {
            if i > 0 {
                s.s(", ");
            }
            s.s("r.c").u(i);
        }
        s.s("\nFROM res r");
        let item_cols: Vec<usize> = (first_item..first_item + n_items).collect();
        match self.q.options.nulls {
            "drop_empty_rows" if !item_cols.is_empty() => {
                let parts: Vec<Sql> = item_cols
                    .iter()
                    .map(|c| sqlf!("r.c", *c, " IS NULL"))
                    .collect();
                s.a(&sqlf!("\nWHERE NOT (", Sql::join(&parts, " AND "), ")"));
            }
            "drop_any" if !item_cols.is_empty() => {
                let parts: Vec<Sql> = item_cols
                    .iter()
                    .map(|c| sqlf!("r.c", *c, " IS NOT NULL"))
                    .collect();
                s.a(&sqlf!("\nWHERE ", Sql::join(&parts, " AND ")));
            }
            _ => {}
        }
        s.s("\nORDER BY ");
        if grouped {
            let mut keys: Vec<Sql> = Vec::new();
            for i in 1..first_item {
                keys.push(sqlf!("r.c", i, " NULLS LAST"));
            }
            match order {
                Some(desc) => s.a(&sqlf!(
                    "r.h_d, r.h_o",
                    if desc { " DESC" } else { " ASC" },
                    " NULLS LAST"
                )),
                None => s.s("r.h_d"),
            };
            if !keys.is_empty() {
                s.s(", ").a(&Sql::join(&keys, ", "));
            }
        } else {
            match (order, self.q.options.sort_id_date) {
                (Some(desc), _) => s.a(&sqlf!(
                    "r.h_d, r.h_o",
                    if desc { " DESC" } else { " ASC" },
                    " NULLS LAST, r.h_id, r.h_ps"
                )),
                (None, true) => s.s("r.h_id, r.h_d, r.h_ps"),
                (None, false) => s.s("r.h_d, r.h_id, r.h_ps"),
            };
        }
        s
    }

    fn final_grouped(&mut self, fr: &Frame) -> QResult<Sql> {
        let mut all = Val::default();
        let mut grp_cols: Vec<Sql> = vec![Sql::of("f.d"), Sql::of("f.tts")];
        let keys = self.q.keys.clone();
        for (i, k) in keys.iter().enumerate() {
            let v = self.eval(fr, &k.expr)?;
            grp_cols.push(sqlf!(v.sql.clone(), " AS k", i));
            all.merge(&v);
        }
        let items = self.q.items.clone();
        let mut agg_sql: Vec<Sql> = Vec::new();
        let mut acount = 0usize;
        let mut aggregate =
            |this: &mut Self, e: &TExpr, all: &mut Val, grp_cols: &mut Vec<Sql>| -> QResult<Sql> {
                Ok(match &e.node {
                    Node::Xs { op, args, .. } => {
                        let mut names: Vec<Sql> = Vec::new();
                        for a in args {
                            let v = this.eval(fr, a)?;
                            grp_cols.push(sqlf!(v.sql.clone(), " AS a", acount));
                            names.push(sqlf!("g.a", acount));
                            acount += 1;
                            all.merge(&v);
                        }
                        let x0 = names.first().cloned().unwrap_or_else(|| Sql::of("NULL"));
                        let x1 = names.get(1).cloned().unwrap_or_else(|| Sql::of("NULL"));
                        match op {
                            XsOp::Avg => sqlf!("avg(", x0, ")"),
                            XsOp::Sum => sqlf!("sum(", x0, ")"),
                            XsOp::Median => sqlf!("median(", x0, ")"),
                            XsOp::Min => sqlf!("min(", x0, ")"),
                            XsOp::Max => sqlf!("max(", x0, ")"),
                            XsOp::Std => sqlf!("stddev_samp(", x0, ")"),
                            XsOp::Var => sqlf!("var_samp(", x0, ")"),
                            XsOp::Skew => sqlf!("skewness(", x0, ")"),
                            XsOp::Kurt => sqlf!("kurtosis(", x0, ")"),
                            XsOp::Count => sqlf!("count(", x0, ")"),
                            XsOp::Quantile(q) => sqlf!(
                                "quantile_cont(",
                                x0,
                                ", ",
                                this.params.float("quantile", *q),
                                ")"
                            ),
                            XsOp::Wavg => sqlf!(
                                "sum(CASE WHEN ",
                                x0.clone(),
                                " IS NOT NULL AND ",
                                x1.clone(),
                                " IS NOT NULL THEN ",
                                x0.clone(),
                                " * ",
                                x1.clone(),
                                " END) / sum(CASE WHEN ",
                                x0,
                                " IS NOT NULL AND ",
                                x1.clone(),
                                " IS NOT NULL THEN ",
                                x1,
                                " END)"
                            ),
                            XsOp::Corr => sqlf!("corr(", x0, ", ", x1, ")"),
                            XsOp::Cov => sqlf!("covar_samp(", x0, ", ", x1, ")"),
                            _ => Sql::of("NULL"),
                        }
                    }
                    Node::Lit(l) => cast_lit(&mut this.params, l),
                    Node::KeyRef(i) => sqlf!("g.k", *i),
                    _ => Sql::of("NULL"),
                })
            };
        for it in &items {
            let s = aggregate(self, &it.expr, &mut all, &mut grp_cols)?;
            agg_sql.push(if it.expr.ty == Ty::Ts {
                sqlf!("make_timestamp_ns(", s, ")")
            } else {
                s
            });
        }
        let order = match &self.q.order {
            None => None,
            Some((o, desc)) => {
                let s = match &o.node {
                    Node::ItemRef(i) => agg_sql.get(*i).cloned().unwrap_or_else(|| Sql::of("NULL")),
                    Node::KeyRef(i) => sqlf!("g.k", *i),
                    _ => aggregate(self, o, &mut all, &mut grp_cols)?,
                };
                Some((s, *desc))
            }
        };
        let qcol = Self::quality(&all.q);
        grp_cols.push(sqlf!(qcol, " AS q"));
        let joins = self.joins(&all.deps);
        self.push_cte(
            Sql::of("grp"),
            sqlf!(
                "SELECT ",
                Sql::join(&grp_cols, ", "),
                "\n  FROM f",
                fr.id,
                " f",
                joins
            ),
        );
        let date = if self.q.options.date_as_timestamp {
            Sql::of("make_timestamp_ns(g.tts)")
        } else {
            Sql::of("g.d")
        };
        let mut cols: Vec<Sql> = vec![date];
        for i in 0..keys.len() {
            cols.push(sqlf!("g.k", i));
        }
        let first_item = cols.len();
        cols.extend(agg_sql.iter().cloned());
        cols.push(Sql::of("nullif(array_to_string(list_sort(list_distinct(flatten(list(string_split(coalesce(g.q, ''), ','))))), ','), '')"));
        let mut res = Sql::of("SELECT ");
        for (i, c) in cols.iter().enumerate() {
            if i > 0 {
                res.s(", ");
            }
            res.a(c).s(" AS c").u(i);
        }
        res.s(", g.d AS h_d");
        if let Some((o, _)) = &order {
            res.a(&sqlf!(", ", o.clone(), " AS h_o"));
        }
        res.s("\n  FROM grp g\n  GROUP BY g.d, g.tts");
        for i in 0..keys.len() {
            res.a(&sqlf!(", g.k", i));
        }
        if let Some(l) = self.q.limit {
            let lp = self.params.int("limit", limit_param(l)?);
            let mut ord = match &order {
                Some((o, desc)) => sqlf!(
                    o.clone(),
                    if *desc { " DESC" } else { " ASC" },
                    " NULLS LAST"
                ),
                None => Sql::new(),
            };
            for i in 0..keys.len() {
                if !ord.is_empty() {
                    ord.s(", ");
                }
                ord.a(&sqlf!("g.k", i, " NULLS LAST"));
            }
            res.a(&sqlf!(
                "\n  QUALIFY row_number() OVER (PARTITION BY g.d ORDER BY ",
                ord,
                ") <= ",
                lp
            ));
        }
        self.push_cte(Sql::of("res"), res);
        Ok(self.final_select(
            cols.len(),
            first_item,
            agg_sql.len(),
            order.map(|(_, d)| d),
            true,
        ))
    }

    // ---- schema ------------------------------------------------------------------------

    fn output_schema(&self) -> Schema {
        let ty = |t: Ty| match t {
            Ty::F64 | Ty::Null => DataType::Float64,
            Ty::I64 => DataType::Int64,
            Ty::Bool => DataType::Boolean,
            Ty::Utf8 => DataType::Utf8,
            Ty::Date => DataType::Date32,
            Ty::Ts => DataType::Timestamp(TimeUnit::Nanosecond, Some(Arc::from("UTC"))),
        };
        let mut fields: Vec<Field> = Vec::new();
        let date_ty = if self.q.options.date_as_timestamp {
            DataType::Timestamp(TimeUnit::Nanosecond, Some(Arc::from("UTC")))
        } else {
            DataType::Date32
        };
        fields.push(Field::new("date", date_ty, false));
        if self.q.keys.is_empty() {
            fields.push(Field::new("figi", DataType::Utf8, false));
            if matches!(
                self.q.universe.carrier(),
                Some(super::ir::Carrier::Holdings | super::ir::Carrier::Portfolio)
            ) {
                fields.push(Field::new("weight", DataType::Float64, true));
            }
            if self.q.multi.is_some() {
                fields.push(Field::new("fiscal_year", DataType::Int64, true));
                fields.push(Field::new("fiscal_period", DataType::Utf8, true));
                fields.push(Field::new("period_end", DataType::Date32, true));
            }
        } else {
            for k in &self.q.keys {
                fields.push(Field::new(k.name.clone(), ty(k.expr.ty), true));
            }
        }
        for it in &self.q.items {
            let mut f = Field::new(it.name.clone(), ty(it.expr.ty), true);
            let mut md: std::collections::HashMap<String, String> =
                std::collections::HashMap::new();
            if let Some(s) = it.scale {
                md.insert("squant.scale".to_owned(), s.as_str().to_owned());
            }
            if let Some(u) = it.unit {
                md.insert("squant.unit".to_owned(), u.to_owned());
            }
            if !md.is_empty() {
                f = f.with_metadata(md);
            }
            fields.push(f);
        }
        fields.push(Field::new("_quality", DataType::Utf8, true));
        let mut md: std::collections::HashMap<String, String> = std::collections::HashMap::new();
        md.insert("squant.as_of".to_owned(), self.q.anchor.as_of.to_string());
        md.insert("squant.pit".to_owned(), self.q.pit.as_str().to_owned());
        md.insert(
            "squant.adjustment".to_owned(),
            self.q.adjust.map_or("none", Adjust::as_str).to_owned(),
        );
        md.insert(
            "squant.catalog_version".to_owned(),
            crate::catalog::CATALOG_VERSION.to_owned(),
        );
        md.insert(
            "squant.functions_version".to_owned(),
            crate::catalog::FUNCTIONS_VERSION.to_owned(),
        );
        md.insert(
            "squant.shape".to_owned(),
            match self.q.shape {
                super::ast::Shape::Long => "long",
                super::ast::Shape::Wide => "wide",
            }
            .to_owned(),
        );
        Schema::new(fields).with_metadata(md)
    }
}

impl FieldNode {
    fn spec_is_multi(&self) -> bool {
        match &self.spec {
            LeafSpec::Fund { sel, .. } | LeafSpec::Est { sel, .. } => sel.is_multi(),
            _ => false,
        }
    }
}

/// Resolved anchor summary (used by `explain`).
#[must_use]
pub fn anchor_summary(a: &Anchor) -> String {
    format!(
        "as_of = {} (date(as_of) = {}, as_of_ns = {})",
        a.as_of,
        a.date,
        a.as_of_ns()
    )
}

/// `limit n` as a bound integer; the type checker already holds it to 1..=20000 (`E109`).
fn limit_param(l: u64) -> QResult<i64> {
    i64::try_from(l).map_err(|_| {
        QueryError::new(
            ErrorCode::InvalidInteger,
            Span::default(),
            "`limit n` needs 1 <= n <= 20000",
        )
    })
}
