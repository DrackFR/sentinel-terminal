//! Bounded AST-JSON reader (SPEC-0015 §4.6.12, §7 [M1] A1-r3 MF-7 (b), (c)).
//!
//! Every case runs from a caller thread with a 256 KiB stack.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

#[path = "fixtures/query/support.rs"]
mod support;

use std::panic::{catch_unwind, AssertUnwindSafe};

use sentinel_squant::query::ast::{
    QueryAst, AST_JSON_MAX_BYTES, AST_JSON_MAX_DEPTH, AST_JSON_MAX_VALUES,
};
use sentinel_squant::query::error::ErrorCode;
use sentinel_squant::query::{compile, parse, CompileInput, QueryError};

const SMALL_STACK: usize = 256 * 1024;

fn on_small_stack<T: Send + 'static>(f: impl FnOnce() -> T + Send + 'static) -> T {
    std::thread::Builder::new()
        .stack_size(SMALL_STACK)
        .spawn(f)
        .unwrap()
        .join()
        .unwrap_or_else(|_| panic!("panicked on the small-stack thread"))
}

fn read(json: String) -> Result<QueryAst, QueryError> {
    on_small_stack(move || QueryAst::from_json(&json))
}

/// JSON nesting depth of a document (iterative, strings skipped).
fn json_depth(s: &str) -> usize {
    let (mut d, mut max, mut in_str, mut esc) = (0usize, 0usize, false, false);
    for c in s.chars() {
        if in_str {
            if esc {
                esc = false;
            } else if c == '\\' {
                esc = true;
            } else if c == '"' {
                in_str = false;
            }
            continue;
        }
        match c {
            '"' => in_str = true,
            '{' | '[' => {
                d += 1;
                max = max.max(d);
            }
            '}' | ']' => d -= 1,
            _ => {}
        }
    }
    max
}

#[test]
fn d_max_covers_the_deepest_canonical_ast_of_depth_64() {
    // The costliest shape: 63 nested named-argument calls, the innermost carrying a named
    // range parameter (`dates = -1M..0D`). AST depth 64.
    let mut e = String::from("px.close(dates = -1M..0D)");
    for _ in 0..63 {
        e = format!("ts.avg(x = {e}, w = 5B)");
    }
    let ast = QueryAst {
        select: vec![sentinel_squant::query::ast::Item {
            alias: None,
            expr: sentinel_squant::query::parser::parse_expr(&e).unwrap(),
        }],
        ..QueryAst::default()
    };
    let json = ast.to_canonical_json().unwrap();
    let d = json_depth(&json);
    assert_eq!(
        d, AST_JSON_MAX_DEPTH,
        "D_max must equal the JSON depth of the deepest depth-64 AST"
    );
    read(json).unwrap();
}

#[test]
fn ten_thousand_levels_fail_e421_without_overflow() {
    let n = 10_000;
    let cases = [
        format!("{}{}", "[".repeat(n), "]".repeat(n)),
        format!("{}1{}", "{\"a\":".repeat(n), "}".repeat(n)),
        // A valid-shaped AST chain: `-(-(-(... px.close)))`.
        format!(
            "{{\"version\":\"squant.query.ast.v1\",\"universe\":null,\"lets\":[],\"wheres\":[],\"select\":[{{\"alias\":null,\"expr\":{}{{\"k\":\"name\",\"v\":\"px.close\"}}{}}}],\"group_by\":null,\"dates\":null,\"as_of\":null,\"order\":null,\"limit\":null,\"shape\":\"long\",\"options\":{{\"nulls\":null,\"sort\":null,\"date_format\":null,\"scale\":null,\"addcols\":null}}}}",
            "{\"k\":\"neg\",\"e\":".repeat(n),
            "}".repeat(n)
        ),
    ];
    for json in cases {
        let len = json.len();
        let e = read(json).unwrap_err();
        assert_eq!(e.code, ErrorCode::AstInputTooLarge, "{e}");
        assert!((e.span.start as usize) < len);
    }
}

#[test]
fn byte_and_value_caps_fail_e421() {
    let big = format!("[{}0]", "0,".repeat(AST_JSON_MAX_BYTES / 2 + 100));
    assert!(big.len() > 300 * 1024 - 100_000);
    let big300 = format!("{{\"version\":\"{}\"}}", "x".repeat(300 * 1024));
    let e = read(big300).unwrap_err();
    assert_eq!(e.code, ErrorCode::AstInputTooLarge, "{e}");
    let e = read(big).unwrap_err();
    assert_eq!(e.code, ErrorCode::AstInputTooLarge, "{e}");
    // The value cap (200,000) cannot be reached through `from_json`: every JSON value costs at
    // least 4/3 bytes, so 256 KiB holds at most 196,608 values and the byte cap fails first.
    // The value cap is exercised on the pre-scan directly (`ast::tests`).
    let near = format!("[{}]", "1[1]".repeat(AST_JSON_MAX_BYTES / 4 - 1));
    assert!(near.len() <= AST_JSON_MAX_BYTES);
    let _ = AST_JSON_MAX_VALUES;
    let e = read(near).unwrap_err();
    assert_ne!(e.code, ErrorCode::AstInputTooLarge, "{e}");
}

#[test]
fn schema_valid_depth_65_fails_e400_and_schema_invalid_fails_e405() {
    let mut e = String::from("px.close");
    for _ in 0..64 {
        e = format!("abs({e})");
    }
    let ast = QueryAst {
        select: vec![sentinel_squant::query::ast::Item {
            alias: None,
            expr: sentinel_squant::query::parser::parse_expr(&e).unwrap(),
        }],
        ..QueryAst::default()
    };
    let json = ast.to_canonical_json().unwrap();
    let err = read(json).unwrap_err();
    assert_eq!(err.code, ErrorCode::QueryTooLarge, "{err}");
    let err = read("{\"version\":\"squant.query.ast.v1\",\"select\":7}".to_owned()).unwrap_err();
    assert_eq!(err.code, ErrorCode::InvalidAst, "{err}");
}

#[test]
fn reference_asts_round_trip_through_the_bounded_reader() {
    for (id, text) in support::reference_queries() {
        let json = parse(&text).unwrap().to_canonical_json().unwrap();
        let ast = read(json.clone()).unwrap_or_else(|e| panic!("{id}: {e}"));
        assert_eq!(ast.to_canonical_json().unwrap(), json, "{id}");
    }
}

// ---- fuzz: ≥ 5,000 mutated AST JSON documents ------------------------------------------

struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        let mut x = self.0;
        x ^= x >> 12;
        x ^= x << 25;
        x ^= x >> 27;
        self.0 = x;
        x.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }

    fn below(&mut self, n: usize) -> usize {
        (self.next() % n.max(1) as u64) as usize
    }
}

const JSON_FRAGMENTS: &[&str] = &[
    "{",
    "}",
    "[",
    "]",
    ",",
    ":",
    "\"",
    "\\",
    "null",
    "true",
    "1e400",
    "-0",
    "99999999999999999999999",
    "{\"k\":\"neg\",\"e\":",
    "{\"k\":\"bin\",\"op\":\"add\",\"l\":",
    "{\"k\":\"call\",\"name\":\"ts.avg\",\"args\":[",
    "{\"a\":\"pos\",\"e\":",
    "\"rel\":{\"n\":-99999999999,\"unit\":\"Y\"}",
    "\"v\":\"3000-01-01T00:00:00Z\"",
    "😀",
];

fn mutate(rng: &mut Rng, base: &str) -> String {
    let mut s: Vec<char> = base.chars().collect();
    for _ in 0..1 + rng.below(4) {
        let at = rng.below(s.len() + 1);
        match rng.below(5) {
            0 => {
                let end = (at + rng.below(16)).min(s.len());
                s.drain(at.min(end)..end);
            }
            1 | 2 => {
                let f = JSON_FRAGMENTS[rng.below(JSON_FRAGMENTS.len())];
                for (k, c) in f.chars().enumerate() {
                    s.insert(at.min(s.len()) + k, c);
                }
            }
            3 => {
                let end = (at + rng.below(60)).min(s.len());
                let dup: Vec<char> = s[at.min(end)..end].to_vec();
                for _ in 0..1 + rng.below(30) {
                    for (k, c) in dup.iter().enumerate() {
                        if s.len() < 300_000 {
                            s.insert(end + k, *c);
                        }
                    }
                }
            }
            _ => {
                if !s.is_empty() {
                    let i = at.min(s.len() - 1);
                    s[i] = JSON_FRAGMENTS[rng.below(JSON_FRAGMENTS.len())]
                        .chars()
                        .next()
                        .unwrap_or(' ');
                }
            }
        }
    }
    s.into_iter().collect()
}

fn generated(rng: &mut Rng) -> String {
    let n = 1 + rng.below(12_000);
    match rng.below(4) {
        0 => format!("{}{}", "[".repeat(n), "]".repeat(n)),
        1 => format!("{}{}", "{\"k\":\"not\",\"e\":".repeat(n), "}".repeat(n)),
        2 => format!("[{}]", vec!["{}"; n * 20].join(",")),
        _ => format!(
            "{{\"select\":[{}]}}",
            vec!["{\"alias\":null,\"expr\":{\"k\":\"null\"}}"; n].join(",")
        ),
    }
}

#[test]
fn fuzzed_ast_json_never_panics_or_overflows() {
    let seeds: Vec<String> = support::reference_queries()
        .into_iter()
        .map(|(_, q)| parse(&q).unwrap().to_canonical_json().unwrap())
        .collect();
    let probe = support::probe_all();
    let (ok, err) = on_small_stack(move || {
        let mut rng = Rng(0xA57_2026_1209_0421);
        let (mut ok, mut err) = (0usize, 0usize);
        for i in 0..5_000 {
            let json = if i % 5 == 4 {
                generated(&mut rng)
            } else {
                let base = &seeds[rng.below(seeds.len())];
                mutate(&mut rng, base)
            };
            let len = json.len();
            let r = catch_unwind(AssertUnwindSafe(|| {
                let ast = QueryAst::from_json(&json)?;
                compile(CompileInput {
                    ast: &ast,
                    datasets: &probe,
                    parquet_root: support::root(),
                })
            }));
            match r {
                Ok(Ok(_)) => ok += 1,
                Ok(Err(e)) => {
                    err += 1;
                    assert!(
                        e.span.start <= e.span.end && e.span.end as usize <= len.max(1) + 1,
                        "case {i}: {e}"
                    );
                }
                Err(_) => panic!(
                    "AST JSON case {i} panicked:\n{}",
                    json.chars().take(500).collect::<String>()
                ),
            }
        }
        (ok, err)
    });
    assert_eq!(ok + err, 5_000);
    assert!(err >= 1_000, "ok={ok} err={err}");
}

#[test]
fn limits_outside_the_bound_fail_e109_on_the_json_path() {
    let probe = support::probe_all();
    let (_, q) = support::reference_queries().into_iter().next().unwrap();
    for limit in [0u64, 20_001, u64::MAX] {
        let mut ast = parse(&q).unwrap();
        ast.limit = Some(limit);
        let ast = read(ast.to_canonical_json().unwrap()).unwrap();
        let e = compile(CompileInput {
            ast: &ast,
            datasets: &probe,
            parquet_root: support::root(),
        })
        .unwrap_err();
        assert_eq!(e.code, ErrorCode::InvalidInteger, "{limit}: {e}");
    }
}
