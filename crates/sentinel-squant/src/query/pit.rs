//! Point-in-time invariants checked on the typed IR before planning (SPEC-0015 §4.7, §4.7.1,
//! §4.6.12).
//!
//! The type checker enforces `E301`–`E303`, `E320`–`E323` and `E127` while resolving the
//! query. This pass re-asserts, over **every** expression of the query (select items, group
//! keys, `where`, `order`, and every `screen(...)` predicate of the universe), the structural
//! invariants the planner relies on, so that a future change to the checker cannot silently
//! produce a look-ahead plan:
//! * every calendar date is representable and its `eval_ts` is computable (`E127`);
//! * per-field calendars, per-field `dates` masks and `holdings(at=)` end on or before
//!   `date(as_of)` (`E323`) — the query calendar itself may extend past `as_of` because its
//!   `eval_ts` is `min(as_of, …)`;
//! * every date/timestamp literal is representable (`E127`);
//! * actuals never select a forward offset (`E322`); estimates select offsets `>= 1`.

use super::dates::{check_date, eval_ts_ns, out_of_range};
use super::error::{ErrorCode, QResult, QueryError, Span};
use super::ir::{LeafSpec, Lit, Node, PeriodSel, TExpr, TQuery, TUniverse};

/// Validates the PIT invariants of a typed query.
pub fn validate(q: &TQuery) -> QResult<()> {
    let as_of_ns = q.anchor.as_of_ns();
    let a = q.anchor.date;
    for (i, c) in q.calendars.iter().enumerate().skip(1) {
        check_date(c.lo, Span::default(), "calendar start")?;
        check_date(c.hi, Span::default(), "calendar end")?;
        let lo_ts = eval_ts_ns(c.lo, as_of_ns)
            .ok_or_else(|| out_of_range(Span::default(), "calendar start"))?;
        let hi_ts = eval_ts_ns(c.hi, as_of_ns)
            .ok_or_else(|| out_of_range(Span::default(), "calendar end"))?;
        if lo_ts > as_of_ns || hi_ts > as_of_ns {
            return Err(bug("calendar cut-off after as_of"));
        }
        if i >= 2 && c.hi > a {
            return Err(QueryError::new(
                ErrorCode::DateAfterAsOf,
                Span::default(),
                "a per-field calendar ends after the `as_of` date",
            ));
        }
    }
    let mut problem: Option<QueryError> = None;
    let mut check = |e: &TExpr| {
        e.walk(&mut |x| {
            if problem.is_some() {
                return;
            }
            match &x.node {
                Node::Lit(Lit::Date(d)) => {
                    if let Err(e) = check_date(*d, Span::default(), "date literal") {
                        problem = Some(e);
                    }
                }
                Node::Lit(Lit::Ts(ns)) if *ns == i64::MAX || *ns == i64::MIN => {
                    problem = Some(out_of_range(Span::default(), "timestamp literal"));
                }
                Node::Field(f) => {
                    if let Some((lo, hi)) = f.mask {
                        if hi > a || lo > hi {
                            problem = Some(QueryError::new(
                                ErrorCode::DateAfterAsOf,
                                Span::default(),
                                "a per-field `dates` mask ends after the `as_of` date",
                            ));
                        }
                    }
                    match &f.spec {
                        LeafSpec::Fund { sel, .. } => {
                            let fwd = match sel {
                                PeriodSel::Offset(k) => *k > 0,
                                PeriodSel::OffsetRange(lo, hi) => *lo > 0 || *hi > 0,
                                _ => false,
                            };
                            if fwd {
                                problem = Some(QueryError::new(
                                    ErrorCode::ForwardOffsetOnActuals,
                                    Span::default(),
                                    "actuals selected a forward offset",
                                ));
                            }
                        }
                        LeafSpec::Est { sel, .. } => {
                            let bad = match sel {
                                PeriodSel::Offset(k) => *k < 1,
                                PeriodSel::OffsetRange(lo, _) => *lo < 1,
                                _ => false,
                            };
                            if bad {
                                problem = Some(bug("estimate offset below 1"));
                            }
                        }
                        _ => {}
                    }
                }
                _ => {}
            }
        });
    };
    for it in q.items.iter().chain(q.keys.iter()) {
        check(&it.expr);
    }
    if let Some(w) = &q.where_pred {
        check(w);
    }
    if let Some((o, _)) = &q.order {
        check(o);
    }
    let mut screens: Vec<&TExpr> = Vec::new();
    let mut at_bad = false;
    walk(&q.universe, &mut |u| match u {
        TUniverse::Screen { pred, .. } => screens.push(pred),
        TUniverse::HoldingsOdi { at: Some(d), .. } | TUniverse::Portfolio { at: Some(d), .. }
            if *d > a =>
        {
            at_bad = true;
        }
        _ => {}
    });
    for s in screens {
        check(s);
    }
    if let Some(e) = problem {
        return Err(e);
    }
    if at_bad {
        return Err(QueryError::new(
            ErrorCode::DateAfterAsOf,
            Span::default(),
            "`holdings(at=)` is after the `as_of` date",
        ));
    }
    Ok(())
}

fn walk<'u>(u: &'u TUniverse, f: &mut dyn FnMut(&'u TUniverse)) {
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

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]
    use super::*;
    use crate::catalog::DatasetProbe;
    use crate::query::{parse, typeck};

    fn typed(text: &str) -> TQuery {
        let ast = parse(text).unwrap();
        typeck::check(
            &ast,
            &DatasetProbe::all_present(),
            &typeck::QueryKwargs::default(),
        )
        .unwrap()
    }

    #[test]
    fn validate_rejects_a_per_field_calendar_after_as_of() {
        let mut q = typed("universe ids(\"FIGI:BBG00SQA0A04\") | select c = px.close(dates = -1M..0D) | as_of 2024-12-31T21:00:00Z adjust raw");
        assert!(validate(&q).is_ok());
        q.calendars[2].hi = jiff::civil::date(2025, 1, 31);
        assert_eq!(validate(&q).unwrap_err().code, ErrorCode::DateAfterAsOf);
    }

    #[test]
    fn validate_walks_screen_predicates_and_order() {
        let mut q = typed("universe screen(ids(\"FIGI:BBG00SQA0A04\"), fa.revenue(offset = -1) > 0) | select c = px.close | order px.close | as_of 2024-12-31T21:00:00Z adjust raw");
        assert!(validate(&q).is_ok());
        // Corrupt the screen predicate's offset into a forward one: the walk must see it.
        if let TUniverse::Screen { pred, .. } = &mut q.universe {
            pred.walk_mut(&mut |x| {
                if let Node::Field(f) = &mut x.node {
                    if let LeafSpec::Fund { sel, .. } = &mut f.spec {
                        *sel = PeriodSel::Offset(1);
                    }
                }
            });
        }
        assert_eq!(
            validate(&q).unwrap_err().code,
            ErrorCode::ForwardOffsetOnActuals
        );
    }

    #[test]
    fn validate_rejects_out_of_range_calendars() {
        let mut q = typed("universe ids(\"FIGI:BBG00SQA0A04\") | select c = px.close | as_of 2024-12-31T21:00:00Z adjust raw");
        q.calendars[1].hi = jiff::civil::date(2300, 1, 1);
        assert_eq!(validate(&q).unwrap_err().code, ErrorCode::DateOutOfRange);
    }
}
