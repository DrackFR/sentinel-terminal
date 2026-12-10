//! `let`-expansion bound (SPEC-0015 §4.6.12, A1-r3 MF-7; PR #82 review round 2, N1/N3).
//!
//! `let` is a macro, so 32 bindings that each use the previous one twice would expand to
//! about 2³² nodes. Before anything is expanded, [`check_let_expansion`]:
//!
//! 1. orders the bindings by dependency with an iterative depth-first search (a cyclic
//!    reference is left to the type checker's `E233`; here it counts as one node);
//! 2. measures each binding once, in that order, with checked `u64` arithmetic: a reference
//!    to `let_j` counts `size(let_j)` nodes and reaches `depth(let_j)` levels below it, read
//!    from the memo — so the measurement never recurses through references, and its own
//!    recursion follows the binding's written depth, which [`super::validate`] has already
//!    bounded by 64 (stack use is provably small);
//! 3. measures every root (`where`, `select`, group keys, `order`, `screen` predicates)
//!    against ONE running total for the whole query.
//!
//! Depth is checked on the way down (before descending) and size at each addition. Crossing
//! 20,000 nodes or depth 64 fails `E400` with the span of the binding or reference that
//! crosses; nothing is ever expanded.

use std::collections::BTreeMap;

use super::ast::{Arg, Expr, ExprKind, PValue, QueryAst, UExpr, UKind};
use super::error::{QResult, QueryError, Span};

/// Maximum expression nodes after `let` expansion, per query (§4.6.12).
pub const MAX_EXPANDED_NODES: u64 = 20_000;
/// Maximum expression depth after `let` expansion (§4.6.12).
pub const MAX_EXPANDED_DEPTH: u64 = 64;

#[derive(Clone, Copy)]
struct Measure {
    size: u64,
    depth: u64,
}

fn too_many(span: Span) -> QueryError {
    QueryError::too_large(
        "more than 20,000 expression nodes after `let` expansion",
        span,
    )
}

fn too_deep(span: Span) -> QueryError {
    QueryError::too_large(
        "expression nested deeper than 64 levels after `let` expansion",
        span,
    )
}

struct Lets<'a> {
    index: BTreeMap<&'a str, usize>,
    memo: Vec<Option<Measure>>,
}

impl Lets<'_> {
    /// Adds `e`'s expanded nodes to `total` (failing at the first crossing) and returns its
    /// expanded depth. `d` is the depth at which `e` sits; it is checked before descending.
    fn measure(&self, e: &Expr, d: u64, total: &mut u64) -> QResult<u64> {
        if d > MAX_EXPANDED_DEPTH {
            return Err(too_deep(e.span));
        }
        if let ExprKind::Name { v } = &e.kind {
            if let Some(&i) = self.index.get(v.as_str()) {
                // A reference: its binding's measure from the memo (a cycle counts as 1).
                let m = self
                    .memo
                    .get(i)
                    .copied()
                    .flatten()
                    .unwrap_or(Measure { size: 1, depth: 1 });
                if (d - 1)
                    .checked_add(m.depth)
                    .is_none_or(|x| x > MAX_EXPANDED_DEPTH)
                {
                    return Err(too_deep(e.span));
                }
                *total = total
                    .checked_add(m.size)
                    .filter(|x| *x <= MAX_EXPANDED_NODES)
                    .ok_or_else(|| too_many(e.span))?;
                return Ok(m.depth);
            }
        }
        *total = total
            .checked_add(1)
            .filter(|x| *x <= MAX_EXPANDED_NODES)
            .ok_or_else(|| too_many(e.span))?;
        let mut deepest = 0u64;
        let mut child = |c: &Expr, total: &mut u64| -> QResult<()> {
            deepest = deepest.max(self.measure(c, d + 1, total)?);
            Ok(())
        };
        match &e.kind {
            ExprKind::Call { args, .. } => {
                for a in args {
                    if let Arg::Pos { e }
                    | Arg::Named {
                        v: PValue::Expr { e },
                        ..
                    } = a
                    {
                        child(e, total)?;
                    }
                }
            }
            ExprKind::Meta { base, .. } => child(base, total)?,
            ExprKind::Neg { e } | ExprKind::Not { e } => child(e, total)?,
            ExprKind::Bin { l, r, .. } => {
                child(l, total)?;
                child(r, total)?;
            }
            ExprKind::In { e, list, .. } => {
                child(e, total)?;
                for x in list {
                    child(x, total)?;
                }
            }
            ExprKind::Between { e, lo, hi, .. } => {
                child(e, total)?;
                child(lo, total)?;
                child(hi, total)?;
            }
            ExprKind::Tuple { items } => {
                for x in items {
                    child(x, total)?;
                }
            }
            _ => {}
        }
        Ok(deepest + 1)
    }
}

/// Binding indices referenced by `e` (iterative walk).
fn references(e: &Expr, index: &BTreeMap<&str, usize>) -> Vec<usize> {
    let mut out = Vec::new();
    let mut stack: Vec<&Expr> = vec![e];
    while let Some(x) = stack.pop() {
        match &x.kind {
            ExprKind::Name { v } => {
                if let Some(&i) = index.get(v.as_str()) {
                    if !out.contains(&i) {
                        out.push(i);
                    }
                }
            }
            ExprKind::Call { args, .. } => {
                for a in args {
                    if let Arg::Pos { e }
                    | Arg::Named {
                        v: PValue::Expr { e },
                        ..
                    } = a
                    {
                        stack.push(e);
                    }
                }
            }
            ExprKind::Meta { base, .. } => stack.push(base),
            ExprKind::Neg { e } | ExprKind::Not { e } => stack.push(e),
            ExprKind::Bin { l, r, .. } => {
                stack.push(l);
                stack.push(r);
            }
            ExprKind::In { e, list, .. } => {
                stack.push(e);
                stack.extend(list.iter());
            }
            ExprKind::Between { e, lo, hi, .. } => {
                stack.push(e);
                stack.push(lo);
                stack.push(hi);
            }
            ExprKind::Tuple { items } => stack.extend(items.iter()),
            _ => {}
        }
    }
    out
}

fn screen_predicates<'a>(u: &'a UExpr, out: &mut Vec<&'a Expr>) {
    let mut stack: Vec<&'a UExpr> = vec![u];
    while let Some(x) = stack.pop() {
        match &x.kind {
            UKind::Screen { base, pred } => {
                out.push(pred);
                stack.push(base);
            }
            UKind::Listing { base, .. } | UKind::Primary { base } => stack.push(base),
            UKind::Set { l, r, .. } => {
                stack.push(l);
                stack.push(r);
            }
            _ => {}
        }
    }
}

/// Checks the expanded size and depth of every `let` binding and of the whole query (one
/// running total across all roots) before anything is expanded (`E400`). Returns the
/// query's expanded node total.
///
/// Precondition: [`super::validate::validate_ast`] has bounded the written depth (≤ 64) and
/// the number of bindings (≤ 32); it calls this function last.
pub fn check_let_expansion(ast: &QueryAst) -> QResult<u64> {
    let n = ast.lets.len();
    let index: BTreeMap<&str, usize> = ast
        .lets
        .iter()
        .enumerate()
        .map(|(i, l)| (l.name.as_str(), i))
        .collect();
    let refs: Vec<Vec<usize>> = ast
        .lets
        .iter()
        .map(|l| references(&l.expr, &index))
        .collect();
    // Iterative DFS post-order: dependencies before dependants.
    let mut state = vec![0u8; n];
    let mut order: Vec<usize> = Vec::with_capacity(n);
    for start in 0..n {
        if state[start] != 0 {
            continue;
        }
        state[start] = 1;
        let mut stack: Vec<(usize, usize)> = vec![(start, 0)];
        while let Some(top) = stack.last_mut() {
            let (v, i) = (top.0, top.1);
            if let Some(&w) = refs[v].get(i) {
                top.1 += 1;
                if state[w] == 0 {
                    state[w] = 1;
                    stack.push((w, 0));
                }
            } else {
                state[v] = 2;
                order.push(v);
                stack.pop();
            }
        }
    }
    let mut lets = Lets {
        index,
        memo: vec![None; n],
    };
    for v in order {
        let l = &ast.lets[v];
        let mut size = 0u64;
        let depth = lets.measure(&l.expr, 1, &mut size).map_err(|mut e| {
            if e.span == Span::default() {
                e.span = l.span;
            }
            e
        })?;
        lets.memo[v] = Some(Measure { size, depth });
    }
    let mut roots: Vec<&Expr> = Vec::new();
    roots.extend(ast.wheres.iter());
    roots.extend(ast.select.iter().map(|i| &i.expr));
    roots.extend(ast.group_by.iter().flatten().map(|i| &i.expr));
    roots.extend(ast.order.iter().map(|o| &o.expr));
    if let Some(u) = &ast.universe {
        screen_predicates(u, &mut roots);
    }
    let mut total = 0u64;
    for r in roots {
        lets.measure(r, 1, &mut total)?;
    }
    Ok(total)
}
