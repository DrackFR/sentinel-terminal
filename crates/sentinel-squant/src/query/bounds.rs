//! Size and depth bounds applied to a canonical AST before any recursive work grows it
//! (SPEC-0015 §4.6.12, A1-r3 MF-7).
//!
//! * [`check_let_expansion`]: `let` is a macro, so 32 bindings that each use the previous one
//!   twice would expand to about 2³² nodes. Before anything is expanded, each binding's
//!   expanded node count and depth are computed in dependency order with checked `u64`
//!   arithmetic (a reference to `let_j` counts as `size(let_j)`), and likewise for every
//!   stage expression that references bindings. Crossing 20,000 nodes or depth 64 (or an
//!   arithmetic overflow) fails `E400` with the span of the first binding or reference that
//!   crosses the cap; nothing is expanded.
//! * [`check_ast_shape`]: the parser's own caps (depth ≤ 64, ≤ 20,000 expression nodes)
//!   re-applied to an AST that arrived as JSON.

use std::collections::BTreeMap;

use super::ast::{Arg, Expr, ExprKind, PValue, QueryAst, UExpr, UKind};
use super::error::{QResult, QueryError, Span};

/// Maximum expression nodes after `let` expansion (§4.6.12).
pub const MAX_EXPANDED_NODES: u64 = 20_000;
/// Maximum expression depth after `let` expansion (§4.6.12).
pub const MAX_EXPANDED_DEPTH: u64 = 64;

#[derive(Clone, Copy)]
struct Measure {
    size: u64,
    depth: u64,
}

struct LetBounds<'a> {
    defs: BTreeMap<&'a str, (&'a Expr, Span)>,
    memo: BTreeMap<&'a str, Measure>,
    active: Vec<&'a str>,
}

fn crossed(what: &str, span: Span) -> QueryError {
    QueryError::too_large(what, span)
}

impl<'a> LetBounds<'a> {
    /// Expanded size and depth of `e`, failing at the first reference that crosses a cap.
    fn measure(&mut self, e: &'a Expr) -> QResult<Measure> {
        if let ExprKind::Name { v } = &e.kind {
            if let Some((def, def_span)) = self.defs.get(v.as_str()).copied() {
                let m = self.binding(v.as_str(), def, def_span)?;
                return Ok(m);
            }
        }
        let mut size: u64 = 1;
        let mut depth: u64 = 0;
        let mut add = |this: &mut Self, child: &'a Expr| -> QResult<()> {
            let m = this.measure(child)?;
            size = size
                .checked_add(m.size)
                .filter(|s| *s <= MAX_EXPANDED_NODES)
                .ok_or_else(|| {
                    crossed(
                        "more than 20,000 expression nodes after `let` expansion",
                        child.span,
                    )
                })?;
            depth = depth.max(m.depth);
            Ok(())
        };
        match &e.kind {
            ExprKind::Call { args, .. } => {
                for a in args {
                    match a {
                        Arg::Pos { e }
                        | Arg::Named {
                            v: PValue::Expr { e },
                            ..
                        } => add(self, e)?,
                        Arg::Named { .. } => {}
                    }
                }
            }
            ExprKind::Meta { base, .. } => add(self, base)?,
            ExprKind::Neg { e } | ExprKind::Not { e } => add(self, e)?,
            ExprKind::Bin { l, r, .. } => {
                add(self, l)?;
                add(self, r)?;
            }
            ExprKind::In { e, list, .. } => {
                add(self, e)?;
                for x in list {
                    add(self, x)?;
                }
            }
            ExprKind::Between { e, lo, hi, .. } => {
                add(self, e)?;
                add(self, lo)?;
                add(self, hi)?;
            }
            ExprKind::Tuple { items } => {
                for x in items {
                    add(self, x)?;
                }
            }
            _ => {}
        }
        let depth = depth
            .checked_add(1)
            .filter(|d| *d <= MAX_EXPANDED_DEPTH)
            .ok_or_else(|| {
                crossed(
                    "expression nested deeper than 64 levels after `let` expansion",
                    e.span,
                )
            })?;
        Ok(Measure { size, depth })
    }

    fn binding(&mut self, name: &'a str, def: &'a Expr, span: Span) -> QResult<Measure> {
        if let Some(m) = self.memo.get(name) {
            return Ok(*m);
        }
        if self.active.contains(&name) {
            // A cycle: the type checker reports it (`E233`); count the reference as a leaf.
            return Ok(Measure { size: 1, depth: 1 });
        }
        self.active.push(name);
        let r = self.measure(def).map_err(|mut e| {
            if e.span == Span::default() {
                e.span = span;
            }
            e
        });
        self.active.pop();
        let m = r?;
        self.memo.insert(name, m);
        Ok(m)
    }
}

fn universe_exprs<'a>(u: &'a UExpr, out: &mut Vec<&'a Expr>) {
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

/// Checks the expanded size and depth of every `let` binding and every stage expression
/// before anything is expanded (`E400`).
pub fn check_let_expansion(ast: &QueryAst) -> QResult<()> {
    let mut b = LetBounds {
        defs: ast
            .lets
            .iter()
            .map(|l| (l.name.as_str(), (&l.expr, l.span)))
            .collect(),
        memo: BTreeMap::new(),
        active: Vec::new(),
    };
    for l in &ast.lets {
        b.binding(l.name.as_str(), &l.expr, l.span)
            .map_err(|mut e| {
                if e.span == Span::default() {
                    e.span = l.span;
                }
                e
            })?;
    }
    let mut roots: Vec<&Expr> = Vec::new();
    roots.extend(ast.wheres.iter());
    roots.extend(ast.select.iter().map(|i| &i.expr));
    if let Some(g) = &ast.group_by {
        roots.extend(g.iter().map(|i| &i.expr));
    }
    if let Some(o) = &ast.order {
        roots.push(&o.expr);
    }
    if let Some(u) = &ast.universe {
        universe_exprs(u, &mut roots);
    }
    for r in roots {
        b.measure(r)?;
    }
    Ok(())
}

/// Depth and node caps of the parser, applied to an AST that did not come from text
/// (`E400`). Iterative: no recursion on the input.
pub fn check_ast_shape(ast: &QueryAst) -> QResult<()> {
    let mut exprs: Vec<(&Expr, u64)> = Vec::new();
    for l in &ast.lets {
        exprs.push((&l.expr, 1));
    }
    for w in &ast.wheres {
        exprs.push((w, 1));
    }
    for i in &ast.select {
        exprs.push((&i.expr, 1));
    }
    if let Some(g) = &ast.group_by {
        for i in g {
            exprs.push((&i.expr, 1));
        }
    }
    if let Some(o) = &ast.order {
        exprs.push((&o.expr, 1));
    }
    if let Some(u) = &ast.universe {
        let mut ustack: Vec<(&UExpr, u64)> = vec![(u, 1)];
        while let Some((x, d)) = ustack.pop() {
            if d > MAX_EXPANDED_DEPTH {
                return Err(crossed("universe nested deeper than 64 levels", x.span));
            }
            match &x.kind {
                UKind::Screen { base, pred } => {
                    exprs.push((pred, d + 1));
                    ustack.push((base, d + 1));
                }
                UKind::Listing { base, .. } | UKind::Primary { base } => ustack.push((base, d + 1)),
                UKind::Set { l, r, .. } => {
                    ustack.push((l, d + 1));
                    ustack.push((r, d + 1));
                }
                _ => {}
            }
        }
    }
    let mut nodes: u64 = 0;
    while let Some((e, d)) = exprs.pop() {
        nodes += 1;
        if nodes > MAX_EXPANDED_NODES {
            return Err(crossed("more than 20,000 expression nodes", e.span));
        }
        if d > MAX_EXPANDED_DEPTH {
            return Err(crossed("expression nested deeper than 64 levels", e.span));
        }
        let c = d + 1;
        match &e.kind {
            ExprKind::Call { args, .. } => {
                for a in args {
                    if let Arg::Pos { e }
                    | Arg::Named {
                        v: PValue::Expr { e },
                        ..
                    } = a
                    {
                        exprs.push((e, c));
                    }
                }
            }
            ExprKind::Meta { base, .. } => exprs.push((base, c)),
            ExprKind::Neg { e } | ExprKind::Not { e } => exprs.push((e, c)),
            ExprKind::Bin { l, r, .. } => {
                exprs.push((l, c));
                exprs.push((r, c));
            }
            ExprKind::In { e, list, .. } => {
                exprs.push((e, c));
                exprs.extend(list.iter().map(|x| (x, c)));
            }
            ExprKind::Between { e, lo, hi, .. } => {
                exprs.push((e, c));
                exprs.push((lo, c));
                exprs.push((hi, c));
            }
            ExprKind::Tuple { items } => exprs.extend(items.iter().map(|x| (x, c))),
            _ => {}
        }
    }
    Ok(())
}
