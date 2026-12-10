//! The single AST validation pass (SPEC-0015 §4.6.12; PR #82 review round 2).
//!
//! Every AST passes [`validate_ast`] before anything else touches it, whatever its origin:
//! the text parser's output ([`super::parse`]), the AST-JSON reader's output
//! ([`super::ast::QueryAst::from_json`]) and every compilation. The pass is iterative (an
//! explicit stack, no recursion on the input) and checks, in this order:
//!
//! 1. the stage caps: ≤ 32 `let` bindings, ≤ 64 select items, ≤ 8 group keys, `limit`;
//! 2. lexical rules the text grammar guarantees: binding names and aliases are `IDENT`
//!    (not a keyword), duplicate `let` names fail `E125`, `as_of`/date/timestamp literals are
//!    in canonical UTC form, names are `IDENT` or dotted field ids, enum words upper-case;
//! 3. the shape caps: expression and universe depth ≤ 64, ≤ 20,000 expression nodes in the
//!    whole AST, ≤ 16 arguments per call, ≤ 1,000 literals per `in` list, strings ≤ 256 bytes,
//!    ≤ 20,000 explicit ids, `PORT:`/`watchlist`/`saved` names in the project-name charset;
//! 4. the `let`-expansion bound with ONE running total across every root
//!    ([`super::bounds::check_let_expansion`]).
//!
//! Every later pass is bounded by these caps: recursion depth by 64, typed-tree and SQL
//! size by the expanded node total (each pass also keeps its own running budget).

use std::collections::BTreeSet;

use jiff::civil::Date;
use jiff::Timestamp;

use super::ast::{
    Arg, DBound, Expr, ExprKind, PValue, QueryAst, RBound, UExpr, UKind, ALL_KWARGS, AST_VERSION,
};
use super::bounds;
use super::error::{ErrorCode, QResult, QueryError, Span};
use super::parser::{KEYWORDS, MAX_CALL_ARGS, MAX_IN_LIST, MAX_LIMIT};

/// Maximum `let` bindings (§4.6.12).
pub const MAX_LETS: usize = 32;
/// Maximum select items (§4.6.12).
pub const MAX_SELECT_ITEMS: usize = 64;
/// Maximum group keys (§4.6.12).
pub const MAX_GROUP_KEYS: usize = 8;
/// Maximum expression / universe nesting depth (§4.6.12).
pub const MAX_DEPTH: u64 = 64;
/// Maximum expression nodes in the whole (unexpanded) AST.
pub const MAX_AST_NODES: u64 = 20_000;
/// Maximum string literal length in bytes (§4.6.12).
pub const MAX_STRING_BYTES: usize = 256;
/// Maximum explicit ids in `ids(...)` (the universe cap).
pub const MAX_IDS: usize = 20_000;
/// Maximum length of a project name (`PORT:`, `watchlist`, `saved`).
pub const MAX_PROJECT_NAME: usize = 64;

/// Sizes measured by [`validate_ast`].
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct AstStats {
    /// Expression nodes in the AST as written (bindings counted once).
    pub ast_nodes: u64,
    /// Expression nodes after `let` expansion, summed over every root.
    pub expanded_nodes: u64,
}

fn invalid(span: Span, msg: impl Into<String>) -> QueryError {
    QueryError::new(ErrorCode::InvalidAst, span, msg)
}

/// `IDENT := [a-z_][a-z0-9_]*` that is not a keyword.
#[must_use]
pub fn is_ident(s: &str) -> bool {
    let b = s.as_bytes();
    !b.is_empty()
        && (b[0].is_ascii_lowercase() || b[0] == b'_')
        && b.iter()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || *c == b'_')
        && !KEYWORDS.contains(&s)
}

/// A name in expression position: `IDENT`, or a dotted id `seg(.seg)+` of lower-case
/// segments (`px.close`, `member.weight`, `ts.avg`).
fn is_name(s: &str) -> bool {
    if is_ident(s) {
        return true;
    }
    let mut parts = s.split('.');
    let Some(first) = parts.next() else {
        return false;
    };
    let seg = |p: &str| {
        !p.is_empty()
            && p.bytes()
                .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'_')
    };
    let mut n = 0;
    for p in parts {
        if !seg(p) {
            return false;
        }
        n += 1;
    }
    n >= 1 && seg(first) && first.as_bytes()[0].is_ascii_lowercase()
}

/// `ENUM := [A-Z][A-Z0-9_]*`.
fn is_enum(s: &str) -> bool {
    let b = s.as_bytes();
    !b.is_empty()
        && b[0].is_ascii_uppercase()
        && b.iter()
            .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || *c == b'_')
}

/// Project names (`PORT:<name>`, `watchlist("<name>")`, `saved("<name>")`) become file names
/// in the M2 executor, so they are restricted to `[A-Za-z0-9][A-Za-z0-9_-]{0,63}`: no path
/// separators, dots or spaces (`PORT:../../etc` fails `E202`).
#[must_use]
pub fn is_project_name(s: &str) -> bool {
    let b = s.as_bytes();
    !b.is_empty()
        && b.len() <= MAX_PROJECT_NAME
        && b[0].is_ascii_alphanumeric()
        && b.iter()
            .all(|c| c.is_ascii_alphanumeric() || *c == b'_' || *c == b'-')
}

fn bad_project_name(span: Span, what: &str) -> QueryError {
    QueryError::new(
        ErrorCode::InvalidIdentifier,
        span,
        format!("{what} must match [A-Za-z0-9][A-Za-z0-9_-]{{0,63}}"),
    )
    .with_hint("project names are file names: letters, digits, `_` and `-` only")
}

/// Canonical `YYYY-MM-DD` (what the parser prints).
fn check_date_lit(v: &str, span: Span) -> QResult<()> {
    match v.parse::<Date>() {
        Ok(d) if d.to_string() == v => Ok(()),
        _ => Err(QueryError::new(
            ErrorCode::InvalidDate,
            span,
            "date literal not in canonical `YYYY-MM-DD` form",
        )),
    }
}

/// Canonical UTC RFC 3339 (`...Z`, upper-case, no offset, no leap second): what the parser
/// stores, so the same instant always has the same AST and `query_hash`.
fn check_ts_lit(v: &str, span: Span) -> QResult<()> {
    match v.parse::<Timestamp>() {
        Ok(t) if t.to_string() == v => Ok(()),
        _ => Err(QueryError::new(
            ErrorCode::InvalidTimestamp,
            span,
            "timestamp not in canonical UTC form (`YYYY-MM-DDTHH:MM:SS[.f]Z`)",
        )
        .with_hint("write the instant in UTC with an upper-case `T` and `Z`")),
    }
}

fn check_dbound(b: &DBound, span: Span) -> QResult<()> {
    match b {
        DBound::Date(v) => check_date_lit(v, span),
        DBound::Ts(v) => check_ts_lit(v, span),
        DBound::Rel { .. } => Ok(()),
    }
}

fn check_str(v: &str, span: Span) -> QResult<()> {
    if v.len() > MAX_STRING_BYTES {
        return Err(QueryError::too_large(
            "string literal longer than 256 bytes",
            span,
        ));
    }
    Ok(())
}

/// Validates an AST (see the module docs). Returns its measured sizes.
pub fn validate_ast(ast: &QueryAst) -> QResult<AstStats> {
    if ast.version != AST_VERSION {
        return Err(invalid(Span::default(), "unsupported AST version"));
    }
    // 1. Stage caps.
    if let Some(l) = ast.lets.get(MAX_LETS) {
        return Err(QueryError::too_large("more than 32 `let` bindings", l.span));
    }
    if let Some(it) = ast.select.get(MAX_SELECT_ITEMS) {
        return Err(QueryError::too_large(
            "more than 64 select items",
            it.expr.span,
        ));
    }
    if let Some(g) = &ast.group_by {
        if let Some(k) = g.get(MAX_GROUP_KEYS) {
            return Err(QueryError::too_large("more than 8 group keys", k.expr.span));
        }
    }
    if let Some(l) = ast.limit {
        if !(1..=MAX_LIMIT).contains(&l) {
            return Err(QueryError::new(
                ErrorCode::InvalidInteger,
                Span::default(),
                "`limit n` needs 1 <= n <= 20000",
            ));
        }
    }
    // 2. Lexical rules of stage-level names and literals.
    let mut seen: BTreeSet<&str> = BTreeSet::new();
    for l in &ast.lets {
        if !is_ident(&l.name) {
            return Err(invalid(l.span, "`let` name is not an identifier"));
        }
        if !seen.insert(l.name.as_str()) {
            return Err(QueryError::new(
                ErrorCode::DuplicateParameter,
                l.span,
                "the same `let` name is bound twice",
            ));
        }
    }
    let items = ast.select.iter().chain(ast.group_by.iter().flatten());
    for it in items {
        if let Some(a) = &it.alias {
            if !is_ident(a) {
                return Err(invalid(it.expr.span, "alias is not an identifier"));
            }
        }
    }
    if let Some(a) = &ast.as_of {
        check_ts_lit(&a.ts, a.span)?;
        if let Some(c) = &a.currency {
            check_str(c, a.span)?;
        }
    }
    if let Some(d) = &ast.dates {
        check_dbound(&d.lo, d.span)?;
        check_dbound(&d.hi, d.span)?;
    }
    // 3. Shape caps (iterative).
    let mut roots: Vec<&Expr> = Vec::new();
    roots.extend(ast.lets.iter().map(|l| &l.expr));
    roots.extend(ast.wheres.iter());
    roots.extend(ast.select.iter().map(|i| &i.expr));
    roots.extend(ast.group_by.iter().flatten().map(|i| &i.expr));
    roots.extend(ast.order.iter().map(|o| &o.expr));
    if let Some(u) = &ast.universe {
        walk_universe(u, &mut roots)?;
    }
    let mut nodes: u64 = 0;
    for r in roots {
        walk_expr(r, &mut nodes)?;
    }
    // 4. `let` expansion, one running total across all roots.
    let expanded = bounds::check_let_expansion(ast)?;
    Ok(AstStats {
        ast_nodes: nodes,
        expanded_nodes: expanded,
    })
}

fn walk_universe<'a>(u: &'a UExpr, preds: &mut Vec<&'a Expr>) -> QResult<()> {
    let mut stack: Vec<(&'a UExpr, u64)> = vec![(u, 1)];
    while let Some((x, d)) = stack.pop() {
        if d > MAX_DEPTH {
            return Err(QueryError::too_large(
                "universe nested deeper than 64 levels",
                x.span,
            ));
        }
        let sp = x.span;
        match &x.kind {
            UKind::Ids { ids } => {
                if ids.len() > MAX_IDS {
                    return Err(QueryError::too_large("more than 20,000 explicit ids", sp));
                }
                for i in ids {
                    check_str(i, sp)?;
                }
            }
            UKind::Members { index } => check_str(index, sp)?,
            UKind::Watchlist { name } => {
                if !is_project_name(name) {
                    return Err(bad_project_name(sp, "a watchlist name"));
                }
            }
            UKind::Saved { name } => {
                if !is_project_name(name) {
                    return Err(bad_project_name(sp, "a saved-universe name"));
                }
            }
            UKind::Holdings { holder, at } => {
                check_str(holder, sp)?;
                if let Some(name) = holder.strip_prefix("PORT:") {
                    if !is_project_name(name) {
                        return Err(bad_project_name(sp, "a `PORT:` portfolio name"));
                    }
                }
                if let Some(b) = at {
                    check_dbound(b, sp)?;
                }
            }
            UKind::Peers { anchor, scheme } => {
                check_str(anchor, sp)?;
                check_str(scheme, sp)?;
            }
            UKind::All { kwargs } => {
                for kw in kwargs {
                    if !ALL_KWARGS.contains(&kw.key.as_str()) {
                        return Err(invalid(sp, "unknown `all(...)` key"));
                    }
                    if kw.values.len() > MAX_IN_LIST {
                        return Err(QueryError::too_large(
                            "more than 1,000 values in an `all(...)` filter",
                            sp,
                        ));
                    }
                    for v in &kw.values {
                        check_str(v, sp)?;
                    }
                }
            }
            UKind::Screen { base, pred } => {
                preds.push(pred);
                stack.push((base, d + 1));
            }
            UKind::Listing { base, mic } => {
                check_str(mic, sp)?;
                stack.push((base, d + 1));
            }
            UKind::Primary { base } => stack.push((base, d + 1)),
            UKind::Set { l, r, .. } => {
                stack.push((l, d + 1));
                stack.push((r, d + 1));
            }
        }
    }
    Ok(())
}

fn walk_expr(root: &Expr, nodes: &mut u64) -> QResult<()> {
    let mut stack: Vec<(&Expr, u64)> = vec![(root, 1)];
    while let Some((e, d)) = stack.pop() {
        *nodes += 1;
        if *nodes > MAX_AST_NODES {
            return Err(QueryError::too_large(
                "more than 20,000 expression nodes",
                e.span,
            ));
        }
        if d > MAX_DEPTH {
            return Err(QueryError::too_large(
                "expression nested deeper than 64 levels",
                e.span,
            ));
        }
        let c = d + 1;
        let sp = e.span;
        match &e.kind {
            ExprKind::Int { .. }
            | ExprKind::Bool { .. }
            | ExprKind::Null
            | ExprKind::Dur { .. }
            | ExprKind::AllWindow => {}
            ExprKind::Num { v } => {
                if !v.is_finite() {
                    return Err(QueryError::new(
                        ErrorCode::InvalidNumericLiteral,
                        sp,
                        "number out of range",
                    ));
                }
            }
            ExprKind::Str { v } => check_str(v, sp)?,
            ExprKind::Date { v } => check_date_lit(v, sp)?,
            ExprKind::Ts { v } => check_ts_lit(v, sp)?,
            ExprKind::Fiscal { quarter, .. } => {
                if quarter.is_some_and(|q| !(1..=4).contains(&q)) {
                    return Err(QueryError::new(
                        ErrorCode::InvalidFiscalLiteral,
                        sp,
                        "fiscal quarter outside 1..4",
                    ));
                }
            }
            ExprKind::Enum { v } => {
                if !is_enum(v) {
                    return Err(invalid(sp, "enum word is not upper-case `[A-Z][A-Z0-9_]*`"));
                }
            }
            ExprKind::Name { v } => {
                if !is_name(v) {
                    return Err(invalid(sp, "name is not an identifier or dotted field id"));
                }
            }
            ExprKind::Call { name, args } => {
                if !is_name(name) {
                    return Err(invalid(sp, "call name is not an identifier or dotted id"));
                }
                if args.len() > MAX_CALL_ARGS {
                    return Err(QueryError::too_large(
                        "more than 16 arguments in one call",
                        sp,
                    ));
                }
                for a in args {
                    match a {
                        Arg::Pos { e } => stack.push((e, c)),
                        Arg::Named { name, v, .. } => {
                            if !is_ident(name) && !KEYWORDS.contains(&name.as_str()) {
                                return Err(invalid(sp, "parameter name is not an identifier"));
                            }
                            match v {
                                PValue::Expr { e } => stack.push((e, c)),
                                PValue::Bound { b, .. } => check_dbound(b, sp)?,
                                PValue::Range { lo, hi, .. } => {
                                    for rb in [lo, hi] {
                                        match rb {
                                            RBound::Date(b) => check_dbound(b, sp)?,
                                            RBound::Fiscal { quarter, .. } => {
                                                if quarter.is_some_and(|q| !(1..=4).contains(&q)) {
                                                    return Err(QueryError::new(
                                                        ErrorCode::InvalidFiscalLiteral,
                                                        sp,
                                                        "fiscal quarter outside 1..4",
                                                    ));
                                                }
                                            }
                                            RBound::Int(_) => {}
                                        }
                                    }
                                }
                                PValue::Fill { .. } => {}
                            }
                        }
                    }
                }
            }
            ExprKind::Meta { base, .. } | ExprKind::Neg { e: base } | ExprKind::Not { e: base } => {
                stack.push((base, c));
            }
            ExprKind::Bin { l, r, .. } => {
                stack.push((l, c));
                stack.push((r, c));
            }
            ExprKind::In { e: x, list, .. } => {
                if list.len() > MAX_IN_LIST {
                    return Err(QueryError::too_large(
                        "more than 1,000 literals in an `in` list",
                        sp,
                    ));
                }
                stack.push((x, c));
                stack.extend(list.iter().map(|y| (y, c)));
            }
            ExprKind::Between { e: x, lo, hi, .. } => {
                stack.push((x, c));
                stack.push((lo, c));
                stack.push((hi, c));
            }
            ExprKind::Tuple { items } => {
                if items.len() > MAX_CALL_ARGS {
                    return Err(QueryError::too_large("more than 16 items in a tuple", sp));
                }
                stack.extend(items.iter().map(|y| (y, c)));
            }
        }
    }
    Ok(())
}
