//! Size linearity (PR #82 review round 2, design direction): typed-tree size, planner steps,
//! CTE count and SQL bytes grow linearly with the validated AST. Each family doubles the
//! input and asserts that every counter at most doubles (after subtracting the size of the
//! same query with the family's part removed), with a small allowance for rounding.
//!
//! Nested step functions (`ts.diff` inside `ts.diff` …) are the one documented exception:
//! the value at `d` needs the inner series at every earlier step it reaches, so planner work
//! grows with depth × depth (depth ≤ 64 by validation), which the last test bounds.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

#[path = "fixtures/query/support.rs"]
mod support;

use sentinel_squant::query::CompileStats;

const ID: &str = "universe ids(\"FIGI:BBG00SQA0A04\", \"FIGI:BBG00SQA0B02\")";
const ASOF: &str = " | as_of 2026-12-04T21:00:00Z adjust raw";

fn stats(text: &str) -> CompileStats {
    support::compile(text)
        .unwrap_or_else(|e| panic!("{e}\n{text}"))
        .stats
}

fn counters(s: &CompileStats) -> [(&'static str, f64); 5] {
    [
        ("expanded_nodes", s.expanded_nodes as f64),
        ("typed_nodes", s.typed_nodes as f64),
        ("plan_steps", s.plan_steps as f64),
        ("ctes", s.ctes as f64),
        ("sql_bytes", s.sql_bytes as f64),
    ]
}

/// `make(n)` doubles from `n` to `2n`; every counter's growth over `make(0)` must stay within
/// `max_ratio` × the growth at `n`.
fn assert_scales(label: &str, make: &dyn Fn(usize) -> String, n: usize, max_ratio: f64) {
    let base = stats(&make(0));
    let one = stats(&make(n));
    let two = stats(&make(2 * n));
    for ((name, b), ((_, x1), (_, x2))) in counters(&base)
        .into_iter()
        .zip(counters(&one).into_iter().zip(counters(&two)))
    {
        let (g1, g2) = (x1 - b, x2 - b);
        if g1 <= 0.0 {
            assert!(
                g2 <= 0.0,
                "{label}: {name} grew from nothing ({x1} -> {x2})"
            );
            continue;
        }
        let ratio = g2 / g1;
        assert!(
            ratio <= max_ratio,
            "{label}: {name} grew {ratio:.2}x when the input doubled ({b} / {x1} / {x2})"
        );
    }
}

#[test]
fn where_stages_scale_linearly() {
    assert_scales(
        "where",
        &|n| {
            let mut s = String::from(ID);
            for i in 0..n {
                s.push_str(&format!(" | where px.close > {i}"));
            }
            format!("{s} | select x = px.close{ASOF}")
        },
        100,
        2.1,
    );
}

#[test]
fn select_items_scale_linearly() {
    assert_scales(
        "select",
        &|n| {
            let mut items = vec!["base = px.close".to_owned()];
            for i in 0..n {
                items.push(format!(
                    "x{i} = px.close * {i} + ts.avg(px.volume, {}B)",
                    i + 2
                ));
            }
            format!("{ID} | select {}{ASOF}", items.join(", "))
        },
        30,
        2.1,
    );
}

#[test]
fn in_lists_scale_linearly() {
    assert_scales(
        "in",
        &|n| {
            let list: Vec<String> = (0..n.max(1)).map(|i| i.to_string()).collect();
            let pred = if n == 0 {
                "px.volume > 0".to_owned()
            } else {
                format!("px.volume in ({})", list.join(", "))
            };
            format!("{ID} | where {pred} | select x = px.close{ASOF}")
        },
        400,
        2.1,
    );
}

#[test]
fn let_chains_scale_linearly() {
    assert_scales(
        "let",
        &|n| {
            let mut s = format!("{ID} | let a0 = px.close");
            for i in 1..=n {
                s.push_str(&format!(" | let a{i} = a{} + {i}", i - 1));
            }
            format!("{s} | select x = a{n}{ASOF}")
        },
        15,
        2.1,
    );
}

#[test]
fn nested_scalar_functions_scale_linearly() {
    assert_scales(
        "abs",
        &|n| {
            format!(
                "{ID} | select x = {}px.close{}{ASOF}",
                "abs(".repeat(n),
                ")".repeat(n)
            )
        },
        30,
        2.1,
    );
    assert_scales(
        "weekday shift",
        &|n| {
            format!(
                "{ID} | select x = year({}eval_date(){}){ASOF}",
                "(".repeat(n),
                " + 1B)".repeat(n)
            )
        },
        25,
        2.1,
    );
}

#[test]
fn shared_subexpressions_are_planned_once() {
    // The same window used by every item is one CTE, however many items use it.
    let one = stats(&format!("{ID} | select a = ts.avg(px.close, 21B){ASOF}"));
    let many = stats(&format!(
        "{ID} | select {}{ASOF}",
        (0..40)
            .map(|i| format!("a{i} = ts.avg(px.close, 21B) + {i}"))
            .collect::<Vec<_>>()
            .join(", ")
    ));
    assert_eq!(one.ctes, many.ctes, "one window CTE for 40 uses");
}

#[test]
fn nested_step_functions_are_bounded_by_depth_squared() {
    // Documented exception: at most quadratic in nesting depth (depth <= 64).
    assert_scales(
        "ts.diff nesting",
        &|n| {
            format!(
                "{ID} | select x = {}px.close{}{ASOF}",
                "ts.diff(".repeat(n),
                ")".repeat(n)
            )
        },
        16,
        4.6,
    );
}
