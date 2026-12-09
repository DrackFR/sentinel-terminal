//! Point-in-time invariants checked on the typed IR before planning (SPEC-0015 §4.7, §4.7.1).
//!
//! The type checker enforces `E301`–`E303` and `E320`–`E323` while resolving the query;
//! this pass re-asserts the structural invariants the planner relies on so a future change
//! to the checker cannot silently produce a look-ahead plan:
//! * every calendar date's knowledge cut-off is `<= as_of` (`eval_ts(d) = min(as_of, …)`);
//! * every per-field `dates` mask ends on or before `date(as_of)`;
//! * `holdings(at=)` dates are on or before `date(as_of)`;
//! * actuals never select a forward offset.

use super::dates::eval_ts_ns;
use super::error::{ErrorCode, QResult, QueryError, Span};
use super::ir::{LeafSpec, Node, PeriodSel, TQuery, TUniverse};

/// Validates the PIT invariants of a typed query.
pub fn validate(q: &TQuery) -> QResult<()> {
    let as_of_ns = q.anchor.as_of_ns();
    for c in q.calendars.iter().skip(1) {
        if eval_ts_ns(c.hi, as_of_ns) > as_of_ns {
            return Err(bug("calendar cut-off after as_of"));
        }
    }
    let mut bad: Option<&'static str> = None;
    let mut check = |e: &super::ir::TExpr| {
        e.walk(&mut |x| {
            if let Node::Field(f) = &x.node {
                if let Some((_, hi)) = f.mask {
                    if hi > q.anchor.date {
                        bad = Some("per-field dates mask after as_of");
                    }
                }
                if let LeafSpec::Fund { sel, .. } = &f.spec {
                    let fwd = match sel {
                        PeriodSel::Offset(k) => *k > 0,
                        PeriodSel::OffsetRange(a, b) => *a > 0 || *b > 0,
                        _ => false,
                    };
                    if fwd {
                        bad = Some("forward offset on actuals");
                    }
                }
            }
        });
    };
    for it in q.items.iter().chain(q.keys.iter()) {
        check(&it.expr);
    }
    if let Some(w) = &q.where_pred {
        check(w);
    }
    if let Some(b) = bad {
        return Err(bug(b));
    }
    let mut at_bad = false;
    walk(&q.universe, &mut |u| {
        if let TUniverse::HoldingsOdi { at: Some(d), .. }
        | TUniverse::Portfolio { at: Some(d), .. } = u
        {
            if *d > q.anchor.date {
                at_bad = true;
            }
        }
    });
    if at_bad {
        return Err(QueryError::new(
            ErrorCode::DateAfterAsOf,
            Span::default(),
            "`holdings(at=)` is after the `as_of` date",
        ));
    }
    Ok(())
}

fn walk(u: &TUniverse, f: &mut dyn FnMut(&TUniverse)) {
    f(u);
    match u {
        TUniverse::Screen { base, .. }
        | TUniverse::Listing { base, .. }
        | TUniverse::Primary { base } => walk(base, f),
        TUniverse::Set { l, r, .. } => {
            walk(l, f);
            walk(r, f);
        }
        _ => {}
    }
}

fn bug(what: &str) -> QueryError {
    QueryError::new(
        ErrorCode::DateAfterAsOf,
        Span::default(),
        format!("internal point-in-time invariant violated: {what}"),
    )
}
