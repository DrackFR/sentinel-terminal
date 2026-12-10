//! Stack margin of the compiler worker (PR #82 review round 2, N1/N9).
//!
//! For every deep shape, the DEEPEST LEGAL input is found (depth `n` compiles, `n + 1`
//! fails `E400`) and must compile `Ok` on a thread with a quarter of
//! [`super::COMPILER_STACK_BYTES`], calling the compiler directly (no worker hop): the
//! worker therefore has at least 4x headroom over the debug-build worst case.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::path::Path;

use super::error::ErrorCode;
use super::{compile_text_on_current_thread, CompiledQuery, QueryError, COMPILER_STACK_BYTES};
use crate::catalog::DatasetProbe;

const HEAD: &str = "universe ids(\"FIGI:BBG00SQA0A04\") | select x = ";
const TAIL: &str = " | as_of 2026-12-04T21:00:00Z adjust raw";

fn on_quarter_stack(text: String) -> Result<CompiledQuery, QueryError> {
    std::thread::Builder::new()
        .stack_size(COMPILER_STACK_BYTES / 4)
        .spawn(move || {
            compile_text_on_current_thread(
                &text,
                &DatasetProbe::all_present(),
                Path::new("/sentinel/data/parquet"),
            )
        })
        .unwrap()
        .join()
        .unwrap_or_else(|_| panic!("panicked on the quarter-stack thread"))
}

/// Largest `n` for which `shape(n)` compiles, with `shape(n + 1)` failing `E400`.
fn deepest(label: &str, shape: &dyn Fn(usize) -> String) -> usize {
    let mut n = 70;
    loop {
        match on_quarter_stack(shape(n)) {
            Ok(_) => {
                let e = on_quarter_stack(shape(n + 1))
                    .err()
                    .unwrap_or_else(|| panic!("{label}: depth {} compiled", n + 1));
                assert_eq!(
                    e.code,
                    ErrorCode::QueryTooLarge,
                    "{label} at {}: {e}",
                    n + 1
                );
                return n;
            }
            Err(e) => {
                assert_eq!(e.code, ErrorCode::QueryTooLarge, "{label} at {n}: {e}");
                assert!(n > 1, "{label}: nothing compiles");
                n -= 1;
            }
        }
    }
}

/// A family of inputs indexed by nesting depth.
type Shape = Box<dyn Fn(usize) -> String>;

fn nested(open: &'static str, core: &'static str, close: &'static str) -> impl Fn(usize) -> String {
    move |n| format!("{HEAD}{}{core}{}{TAIL}", open.repeat(n), close.repeat(n))
}

#[test]
fn deepest_legal_inputs_compile_on_a_quarter_of_the_compiler_stack() {
    let shapes: Vec<(&str, Shape, usize)> = vec![
        (
            "parentheses",
            Box::new(nested("(", "px.close + 1", ")")),
            63,
        ),
        ("abs", Box::new(nested("abs(", "px.close", ")")), 63),
        ("unary minus", Box::new(nested("-", "px.close", "")), 63),
        ("not", Box::new(nested("not ", "px.close > 1", "")), 62),
        (
            "coalesce",
            Box::new(nested("coalesce(1, ", "val.ev_ebitda", ")")),
            59,
        ),
        (
            "ts.avg",
            Box::new(nested("ts.avg(", "px.close", ", 5B)")),
            63,
        ),
        (
            "ts.lag",
            Box::new(nested("ts.lag(", "px.close", ", 1)")),
            63,
        ),
        ("ts.diff", Box::new(nested("ts.diff(", "px.close", ")")), 63),
        (
            "ts.pct_change",
            Box::new(nested("ts.pct_change(", "px.close", ")")),
            63,
        ),
        (
            "ts.ret",
            Box::new(nested("ts.ret(1, ", "px.close", ")")),
            63,
        ),
        ("xs.rank", Box::new(nested("xs.rank(", "px.close", ")")), 63),
        (
            "screens",
            Box::new(|n: usize| {
                format!(
                    "universe {}members(\"IDX:IBOV\"){} | select c = px.close{TAIL}",
                    "screen(".repeat(n),
                    ", px.close > 0)".repeat(n)
                )
            }),
            63,
        ),
        (
            "let chain",
            Box::new(|n: usize| {
                let mut s = String::from("universe ids(\"FIGI:BBG00SQA0A04\") | let a0 = px.close");
                for i in 1..n {
                    s.push_str(&format!(" | let a{i} = abs(a{})", i - 1));
                }
                format!("{s} | select x = a{}{TAIL}", n - 1)
            }),
            31,
        ),
    ];
    for (label, shape, at_least) in shapes {
        let n = deepest(label, shape.as_ref());
        assert!(
            n >= at_least,
            "{label}: deepest legal depth {n} < {at_least}"
        );
        on_quarter_stack(shape(n)).unwrap_or_else(|e| panic!("{label} at {n}: {e}"));
    }
}
