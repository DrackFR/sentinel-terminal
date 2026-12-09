//! Every hostile input of the PR #82 review, round 2 (N1–N6 and the `PORT:` suspicion), as a
//! named regression test. Each runs from a caller thread with a 1 MiB stack and asserts the
//! error code (or success), a wall-time bound and a peak-allocation bound (counting
//! allocator). `hostile_inputs_regression_table` runs them all and prints the table pasted in
//! the PR body (`cargo test -p sentinel-squant --test query_hostile -- --nocapture`).
//!
//! The counting allocator is the only `unsafe` here: implementing `GlobalAlloc` requires an
//! `unsafe impl`; every call is forwarded to `System` unchanged.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::print_stderr,
    unsafe_code
)]

#[path = "fixtures/query/support.rs"]
mod support;

use std::alloc::{GlobalAlloc, Layout, System};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use sentinel_squant::query::ast::QueryAst;
use sentinel_squant::query::error::ErrorCode;
use sentinel_squant::query::{compile, CompileInput, CompiledQuery, QueryError};
use serde_json::Value;

struct Counting;

static CURRENT: AtomicUsize = AtomicUsize::new(0);
static PEAK: AtomicUsize = AtomicUsize::new(0);

// SAFETY: every method forwards to `System` with the caller's arguments unchanged; the
// counters are plain atomics and never affect the returned pointers.
unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        let p = unsafe { System.alloc(layout) };
        if !p.is_null() {
            let now = CURRENT.fetch_add(layout.size(), Ordering::Relaxed) + layout.size();
            PEAK.fetch_max(now, Ordering::Relaxed);
        }
        p
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        unsafe { System.dealloc(ptr, layout) };
        CURRENT.fetch_sub(layout.size(), Ordering::Relaxed);
    }
}

#[global_allocator]
static GLOBAL: Counting = Counting;

static SERIAL: Mutex<()> = Mutex::new(());

/// Debug-build bounds per hostile input.
const MAX_TIME: Duration = Duration::from_secs(2);
const MAX_ALLOC: usize = 128 * 1024 * 1024;
const CALLER_STACK: usize = 1024 * 1024;

enum Input {
    Text(String),
    Json(String),
}

struct Case {
    name: &'static str,
    input: Input,
    /// `None` = must compile.
    expect: Option<ErrorCode>,
}

struct Outcome {
    result: Result<CompiledQuery, QueryError>,
    bytes: usize,
    elapsed: Duration,
    peak: usize,
}

fn run(case: &Case) -> Outcome {
    let (bytes, job): (
        usize,
        Box<dyn FnOnce() -> Result<CompiledQuery, QueryError> + Send>,
    ) = match &case.input {
        Input::Text(t) => {
            let t = t.clone();
            (t.len(), Box::new(move || support::compile(&t)))
        }
        Input::Json(j) => {
            let j = j.clone();
            (
                j.len(),
                Box::new(move || {
                    let ast = QueryAst::from_json(&j)?;
                    compile(CompileInput {
                        ast: &ast,
                        datasets: &support::probe_all(),
                        parquet_root: support::root(),
                    })
                }),
            )
        }
    };
    let base = CURRENT.load(Ordering::Relaxed);
    PEAK.store(base, Ordering::Relaxed);
    let t = Instant::now();
    let result = std::thread::Builder::new()
        .stack_size(CALLER_STACK)
        .spawn(job)
        .unwrap()
        .join()
        .unwrap_or_else(|_| panic!("{}: panicked", case.name));
    let elapsed = t.elapsed();
    let peak = PEAK.load(Ordering::Relaxed).saturating_sub(base);
    Outcome {
        result,
        bytes,
        elapsed,
        peak,
    }
}

fn check(case: &Case) -> Outcome {
    let o = run(case);
    match (&o.result, case.expect) {
        (Ok(_), None) => {}
        (Err(e), Some(code)) => assert_eq!(e.code, code, "{}: {e}", case.name),
        (Ok(_), Some(code)) => panic!("{}: compiled, expected {}", case.name, code.code()),
        (Err(e), None) => panic!("{}: expected success, got {e}", case.name),
    }
    assert!(o.elapsed < MAX_TIME, "{}: took {:?}", case.name, o.elapsed);
    assert!(
        o.peak < MAX_ALLOC,
        "{}: peak allocation {} bytes",
        case.name,
        o.peak
    );
    o
}

const ID: &str = "universe ids(\"FIGI:BBG00SQA0A04\")";
const ASOF: &str = " | as_of 2026-12-04T21:00:00Z adjust raw";

fn doubling(n: usize) -> String {
    let mut s = format!("{ID} | let a0 = px.close");
    for i in 1..=n {
        s.push_str(&format!(" | let a{i} = a{} + a{}", i - 1, i - 1));
    }
    s
}

/// Canonical JSON of a parsed (unvalidated) query, as a mutable value.
fn json_of(text: &str) -> Value {
    let ast = sentinel_squant::query::parser::parse(text).unwrap();
    serde_json::from_str(&ast.to_canonical_json().unwrap()).unwrap()
}

fn base_json() -> Value {
    json_of(&format!("{ID} | let a = px.close | select x = a{ASOF}"))
}

fn first_select_expr(v: &mut Value) -> &mut Value {
    &mut v["select"][0]["expr"]
}

// ---- N1: stack overflow in the `let` bound ---------------------------------------------

fn n1_hundred_bindings_of_sixty_minus() -> Case {
    let mut s = String::from(ID);
    for i in 0..100 {
        s.push_str(&format!(" | let b{i} = {}b{}", "-".repeat(60), i + 1));
    }
    s.push_str(" | let b100 = px.close | select x = b0");
    s.push_str(ASOF);
    Case {
        name: "N1 100 bindings `------…(60)<next>` (text)",
        input: Input::Text(s),
        expect: Some(ErrorCode::QueryTooLarge),
    }
}

fn n1_thirty_two_bindings_of_sixty_minus() -> Case {
    let mut s = String::from(ID);
    for i in 0..31 {
        s.push_str(&format!(" | let b{i} = {}b{}", "-".repeat(60), i + 1));
    }
    s.push_str(" | let b31 = px.close | select x = b0");
    s.push_str(ASOF);
    Case {
        name: "N1 32 bindings `------…(60)<next>` (text, legal count)",
        input: Input::Text(s),
        expect: Some(ErrorCode::QueryTooLarge),
    }
}

fn n1_three_thousand_forward_lets_json() -> Case {
    let mut v = base_json();
    let lets: Vec<Value> = (0..3000)
        .map(|i| {
            let next = if i == 2999 {
                serde_json::json!({"k": "name", "v": "px.close"})
            } else {
                serde_json::json!({"k": "neg", "e": {"k": "name", "v": format!("a{}", i + 1)}})
            };
            serde_json::json!({"name": format!("a{i}"), "expr": next})
        })
        .collect();
    v["lets"] = Value::Array(lets);
    *first_select_expr(&mut v) = serde_json::json!({"k": "name", "v": "a0"});
    Case {
        name: "N1 3,000 forward-chained lets (AST JSON)",
        input: Input::Json(v.to_string()),
        expect: Some(ErrorCode::QueryTooLarge),
    }
}

// ---- N2: exponential typing without `let` ----------------------------------------------

fn nested(f: &str, depth: usize) -> String {
    format!("{}px.close{}", f.repeat(depth), ")".repeat(depth))
}

fn n2_pct_change(depth: usize, name: &'static str) -> Case {
    Case {
        name,
        input: Input::Text(format!(
            "{ID} | where {} > 0 | select x = px.close{ASOF}",
            nested("ts.pct_change(", depth)
        )),
        expect: None,
    }
}

fn n2_pct_change_16() -> Case {
    n2_pct_change(16, "N2 `where ts.pct_change(…16 deep…) > 0`")
}

fn n2_pct_change_18() -> Case {
    n2_pct_change(18, "N2 `where ts.pct_change(…18 deep…) > 0`")
}

fn n2_pct_change_62() -> Case {
    n2_pct_change(
        62,
        "N2 `where ts.pct_change(…62 deep…) > 0` (deepest legal)",
    )
}

fn alternating(depth: usize) -> String {
    let mut e = String::from("px.close");
    for i in 0..depth {
        e = if i % 2 == 0 {
            format!("ts.diff({e})")
        } else {
            format!("ts.ret(1, {e})")
        };
    }
    format!("{ID} | select x = {e}{ASOF}")
}

/// Mixed step kinds need the base series at every distinct (shift, cut) pair, which grows
/// with the number of distinct lag paths; the planner budget fails such a query fast.
fn n2_diff_and_ret_62() -> Case {
    Case {
        name: "N2 62 alternating `ts.diff` / `ts.ret` levels (planner budget)",
        input: Input::Text(alternating(62)),
        expect: Some(ErrorCode::QueryTooLarge),
    }
}

fn n2_diff_and_ret_10() -> Case {
    Case {
        name: "N2 10 alternating `ts.diff` / `ts.ret` levels",
        input: Input::Text(alternating(10)),
        expect: None,
    }
}

// ---- N3: the node cap is per query -----------------------------------------------------

fn wheres_on_a13(n: usize, name: &'static str) -> Case {
    let mut s = doubling(13);
    for _ in 0..n {
        s.push_str(" | where a13 > 0");
    }
    s.push_str(" | select x = px.close");
    s.push_str(ASOF);
    Case {
        name,
        input: Input::Text(s),
        expect: Some(ErrorCode::QueryTooLarge),
    }
}

fn n3_fifty_wheres() -> Case {
    wheres_on_a13(50, "N3 `let a13` (16,383 nodes) + 50 × `where a13 > 0`")
}

fn n3_hundred_fifty_wheres() -> Case {
    wheres_on_a13(150, "N3 `let a13` + 150 × `where a13 > 0`")
}

fn n3_twenty_nested_screens() -> Case {
    let mut s = doubling(13);
    let u = format!(
        "{}ids(\"FIGI:BBG00SQA0A04\"){}",
        "screen(".repeat(20),
        ", a13 > 0)".repeat(20)
    );
    s = s.replacen("ids(\"FIGI:BBG00SQA0A04\")", &u, 1);
    s.push_str(" | select x = px.close");
    s.push_str(ASOF);
    Case {
        name: "N3 20 nested `screen(…, a13 > 0)`",
        input: Input::Text(s),
        expect: Some(ErrorCode::QueryTooLarge),
    }
}

fn n3_two_items_of_a13() -> Case {
    let s = format!("{} | select x = a13, y = a13{ASOF}", doubling(13));
    Case {
        name: "N3 `select x = a13, y = a13` (32,766 expanded nodes)",
        input: Input::Text(s),
        expect: Some(ErrorCode::QueryTooLarge),
    }
}

// ---- N4: the AST-JSON path skips parser-only limits -------------------------------------

fn json_case(name: &'static str, expect: ErrorCode, f: &dyn Fn(&mut Value)) -> Case {
    let mut v = base_json();
    f(&mut v);
    Case {
        name,
        input: Input::Json(v.to_string()),
        expect: Some(expect),
    }
}

fn n4_in_list_of_5000() -> Case {
    json_case(
        "N4 JSON `in` list of 5,000 literals",
        ErrorCode::QueryTooLarge,
        &|v| {
            let list: Vec<Value> = (0..5000)
                .map(|i| serde_json::json!({"k": "int", "v": i}))
                .collect();
            *first_select_expr(v) = serde_json::json!({"k": "in", "e": {"k": "name", "v": "px.close"}, "list": list, "neg": false});
        },
    )
}

fn n4_greatest_40_args() -> Case {
    json_case(
        "N4 JSON `greatest(...)` with 40 arguments",
        ErrorCode::QueryTooLarge,
        &|v| {
            let args: Vec<Value> = (0..40)
                .map(|_| serde_json::json!({"a": "pos", "e": {"k": "name", "v": "px.close"}}))
                .collect();
            *first_select_expr(v) =
                serde_json::json!({"k": "call", "name": "greatest", "args": args});
        },
    )
}

fn n4_string_of_100kb() -> Case {
    json_case(
        "N4 JSON string literal of 100 KB",
        ErrorCode::QueryTooLarge,
        &|v| {
            *first_select_expr(v) = serde_json::json!({"k": "str", "v": "x".repeat(100_000)});
        },
    )
}

fn n4_duplicate_let() -> Case {
    json_case(
        "N4 JSON duplicate `let` name",
        ErrorCode::DuplicateParameter,
        &|v| {
            let l = v["lets"][0].clone();
            v["lets"].as_array_mut().unwrap().push(l);
        },
    )
}

fn n4_empty_let_name() -> Case {
    json_case("N4 JSON empty `let` name", ErrorCode::InvalidAst, &|v| {
        v["lets"][0]["name"] = Value::from("");
    })
}

fn n4_dotted_let_name() -> Case {
    json_case(
        "N4 JSON dotted `let` name `px.close`",
        ErrorCode::InvalidAst,
        &|v| {
            v["lets"][0]["name"] = Value::from("px.close");
        },
    )
}

fn n4_alias_with_quote_newline() -> Case {
    json_case("N4 JSON alias `a\"b\\n__c`", ErrorCode::InvalidAst, &|v| {
        v["select"][0]["alias"] = Value::from("a\"b\n__c");
    })
}

fn n4_as_of_offset() -> Case {
    json_case(
        "N4 JSON `as_of` with `+02:00`",
        ErrorCode::InvalidTimestamp,
        &|v| {
            v["as_of"]["ts"] = Value::from("2026-12-04T23:00:00+02:00");
        },
    )
}

fn n4_as_of_lower_case() -> Case {
    json_case(
        "N4 JSON `as_of` with lower-case `t`/`z`",
        ErrorCode::InvalidTimestamp,
        &|v| {
            v["as_of"]["ts"] = Value::from("2026-12-04t21:00:00z");
        },
    )
}

fn n4_as_of_leap_second() -> Case {
    json_case(
        "N4 JSON `as_of` leap second `23:59:60Z`",
        ErrorCode::InvalidTimestamp,
        &|v| {
            v["as_of"]["ts"] = Value::from("2016-12-31T23:59:60Z");
        },
    )
}

// ---- suspicion: `PORT:` names reach M2's file materialisation --------------------------

fn port_path_text() -> Case {
    Case {
        name: "`holdings(\"PORT:../../etc\")` (text)",
        input: Input::Text(
            "universe holdings(\"PORT:../../etc\") | select w = member.weight | as_of 2026-12-04T21:00:00Z"
                .to_owned(),
        ),
        expect: Some(ErrorCode::InvalidIdentifier),
    }
}

fn port_path_json() -> Case {
    json_case(
        "`PORT:../../etc` (AST JSON)",
        ErrorCode::InvalidIdentifier,
        &|v| {
            v["universe"] =
                serde_json::json!({"u": "holdings", "holder": "PORT:../../etc", "at": null});
        },
    )
}

fn all_cases() -> Vec<Case> {
    vec![
        n1_hundred_bindings_of_sixty_minus(),
        n1_thirty_two_bindings_of_sixty_minus(),
        n1_three_thousand_forward_lets_json(),
        n2_pct_change_16(),
        n2_pct_change_18(),
        n2_pct_change_62(),
        n2_diff_and_ret_62(),
        n2_diff_and_ret_10(),
        n3_fifty_wheres(),
        n3_hundred_fifty_wheres(),
        n3_twenty_nested_screens(),
        n3_two_items_of_a13(),
        n4_in_list_of_5000(),
        n4_greatest_40_args(),
        n4_string_of_100kb(),
        n4_duplicate_let(),
        n4_empty_let_name(),
        n4_dotted_let_name(),
        n4_alias_with_quote_newline(),
        n4_as_of_offset(),
        n4_as_of_lower_case(),
        n4_as_of_leap_second(),
        port_path_text(),
        port_path_json(),
    ]
}

macro_rules! named {
    ($($test:ident => $case:ident),* $(,)?) => {
        $(
            #[test]
            fn $test() {
                let _g = SERIAL.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
                check(&$case());
            }
        )*
    };
}

named! {
    n1_hundred_minus_chained_bindings_fail_fast => n1_hundred_bindings_of_sixty_minus,
    n1_thirty_two_minus_chained_bindings_fail_on_depth => n1_thirty_two_bindings_of_sixty_minus,
    n1_three_thousand_json_lets_fail_fast => n1_three_thousand_forward_lets_json,
    n2_pct_change_16_deep_compiles_fast => n2_pct_change_16,
    n2_pct_change_18_deep_compiles_fast => n2_pct_change_18,
    n2_pct_change_62_deep_compiles_fast => n2_pct_change_62,
    n2_diff_and_ret_62_deep_fail_fast_on_the_planner_budget => n2_diff_and_ret_62,
    n2_diff_and_ret_10_deep_compile_fast => n2_diff_and_ret_10,
    n3_fifty_wheres_hit_the_per_query_cap => n3_fifty_wheres,
    n3_hundred_fifty_wheres_hit_the_per_query_cap => n3_hundred_fifty_wheres,
    n3_twenty_nested_screens_hit_the_per_query_cap => n3_twenty_nested_screens,
    n3_two_items_sharing_a_binding_hit_the_per_query_cap => n3_two_items_of_a13,
    n4_json_in_list_cap => n4_in_list_of_5000,
    n4_json_argument_cap => n4_greatest_40_args,
    n4_json_string_cap => n4_string_of_100kb,
    n4_json_duplicate_let => n4_duplicate_let,
    n4_json_empty_let_name => n4_empty_let_name,
    n4_json_dotted_let_name => n4_dotted_let_name,
    n4_json_alias_lexical_rule => n4_alias_with_quote_newline,
    n4_json_as_of_offset => n4_as_of_offset,
    n4_json_as_of_lower_case => n4_as_of_lower_case,
    n4_json_as_of_leap_second => n4_as_of_leap_second,
    port_names_cannot_be_paths_in_text => port_path_text,
    port_names_cannot_be_paths_in_json => port_path_json,
}

#[test]
fn hostile_inputs_regression_table() {
    let _g = SERIAL
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let mut rows = Vec::new();
    for case in all_cases() {
        let o = check(&case);
        let (result, sql) = match &o.result {
            Ok(c) => ("Ok".to_owned(), c.sql.len().to_string()),
            Err(e) => (e.code.code().to_owned(), "—".to_owned()),
        };
        rows.push(format!(
            "| {} | {} B | {result} | {:.1} ms | {:.2} MiB | {sql} |",
            case.name,
            o.bytes,
            o.elapsed.as_secs_f64() * 1e3,
            o.peak as f64 / (1024.0 * 1024.0)
        ));
    }
    eprintln!("| Hostile input | Input size | Result | Wall time | Peak allocation | SQL bytes |");
    eprintln!("|---|---|---|---|---|---|");
    for r in rows {
        eprintln!("{r}");
    }
}
