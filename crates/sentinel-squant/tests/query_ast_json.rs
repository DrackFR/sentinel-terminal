//! Bounded AST-JSON reader (SPEC-0015 §4.6.12, §7 [M1] A1-r3 MF-7 (b), (c)).
//!
//! Every case runs from a caller thread with a 256 KiB stack.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

#[path = "fixtures/query/support.rs"]
mod support;

use sentinel_squant::query::ast::query_to_sqq;
use sentinel_squant::query::ast::{
    QueryAst, AST_JSON_MAX_BYTES, AST_JSON_MAX_DEPTH, AST_JSON_MAX_VALUES,
};
use sentinel_squant::query::error::ErrorCode;
use sentinel_squant::query::{parse, QueryError};
use serde_json::Value;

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

#[test]
fn limits_outside_the_bound_fail_e109_on_the_json_path() {
    let (_, q) = support::reference_queries().into_iter().next().unwrap();
    for limit in [0u64, 20_001, u64::MAX] {
        let mut ast = parse(&q).unwrap();
        ast.limit = Some(limit);
        let e = read(ast.to_canonical_json().unwrap()).unwrap_err();
        assert_eq!(e.code, ErrorCode::InvalidInteger, "{limit}: {e}");
    }
}

// ---- N4 properties: one validation, one canonical form ---------------------------------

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

/// Grammar-preserving text substitutions (each keeps the query parseable most of the time).
const SUBSTITUTIONS: &[(&str, &[&str])] = &[
    (
        "px.close",
        &[
            "px.open",
            "px.high",
            "(px.close + 1)",
            "-px.close",
            "abs(px.close)",
        ],
    ),
    ("5B", &["21B", "1M", "63B"]),
    (
        "2024-12-31T21:00:00Z",
        &["2024-12-31T21:00:00.5Z", "2025-01-02T00:00:00Z"],
    ),
    (
        " | as_of ",
        &[
            " | where px.close > 0 | as_of ",
            " | let zz = px.close | as_of ",
        ],
    ),
    ("select ", &["select q0 = px.volume, ", "select "]),
    ("0.05", &["0.1", "5e-2"]),
];

fn text_variant(rng: &mut Rng, base: &str) -> String {
    let mut s = base.to_owned();
    for _ in 0..1 + rng.below(3) {
        let (from, tos) = SUBSTITUTIONS[rng.below(SUBSTITUTIONS.len())];
        if let Some(i) = s.find(from) {
            let to = tos[rng.below(tos.len())];
            s.replace_range(i..i + from.len(), to);
        }
    }
    s
}

/// N4 (a): for valid texts, `parse → to_json → from_json → validate` gives back the same AST
/// and the same `query_hash`.
#[test]
fn valid_texts_round_trip_through_the_json_reader_with_the_same_hash() {
    let mut corpus: Vec<String> = support::reference_queries()
        .into_iter()
        .map(|(_, q)| q)
        .collect();
    corpus.extend(support::PRODUCTIONS.iter().map(|p| support::bind(p)));
    let mut rng = Rng(0x0004_2026_1209_0082);
    let mut checked = 0usize;
    for i in 0..2_000 {
        let base = &corpus[i % corpus.len()];
        let text = if i < corpus.len() {
            base.clone()
        } else {
            text_variant(&mut rng, base)
        };
        let Ok(ast) = parse(&text) else { continue };
        let json = ast.to_canonical_json().unwrap();
        let back = read(json.clone()).unwrap_or_else(|e| panic!("{text}\n{e}"));
        assert_eq!(back.to_canonical_json().unwrap(), json, "{text}");
        assert_eq!(
            back.query_hash().unwrap(),
            ast.query_hash().unwrap(),
            "{text}"
        );
        checked += 1;
    }
    assert!(checked >= 1_000, "only {checked} valid texts");
}

const ADVERSARIAL_STRINGS: &[&str] = &[
    "",
    "a.b",
    "A",
    "x y",
    "a\"b",
    "__c",
    "2024-01-01",
    "2024-01-01T00:00:00+02:00",
    "2024-01-01t00:00:00z",
    "PORT:../x",
    "ts.avg",
    "rolling",
    "true",
    "rank",
    "px.close",
    "FIGI:BBG00SQA0A04",
    "ODI:",
    "ntm",
    "NTM",
    "BF1",
    "\u{0}",
    "😀",
];

fn paths(v: &Value, at: String, out: &mut Vec<String>) {
    match v {
        Value::Object(m) => {
            for (k, x) in m {
                paths(x, format!("{at}/{k}"), out);
            }
        }
        Value::Array(a) => {
            for (i, x) in a.iter().enumerate() {
                paths(x, format!("{at}/{i}"), out);
            }
        }
        _ => {}
    }
    out.push(at);
}

fn mutate_value(rng: &mut Rng, v: &mut Value) {
    let mut ps = Vec::new();
    paths(v, String::new(), &mut ps);
    let p = ps[rng.below(ps.len())].clone();
    let Some(x) = v.pointer_mut(&p) else { return };
    match x {
        Value::String(_) | Value::Null => {
            *x = Value::from(ADVERSARIAL_STRINGS[rng.below(ADVERSARIAL_STRINGS.len())]);
        }
        Value::Number(_) => {
            let n: [f64; 6] = [-1.0, 0.0, 1e300, 9.3e18, 0.5, 7831.0];
            *x = serde_json::json!(n[rng.below(n.len())]);
        }
        Value::Bool(b) => *b = !*b,
        Value::Array(a) => {
            if !a.is_empty() {
                let i = rng.below(a.len());
                if rng.below(2) == 0 {
                    let d = a[i].clone();
                    a.push(d);
                } else {
                    a.remove(i);
                }
            }
        }
        Value::Object(_) => {}
    }
}

/// N4 (b): anything the AST-JSON reader accepts is something the text grammar produces:
/// printing it as SQQ and parsing that text gives back the same AST.
#[test]
fn accepted_json_is_something_the_text_grammar_produces() {
    let seeds: Vec<Value> = support::reference_queries()
        .into_iter()
        .map(|(_, q)| {
            serde_json::from_str(&parse(&q).unwrap().to_canonical_json().unwrap()).unwrap()
        })
        .collect();
    let mut rng = Rng(0x0004_B202_6120_9001);
    let (mut accepted, mut rejected) = (0usize, 0usize);
    for i in 0..3_000 {
        let mut v = seeds[i % seeds.len()].clone();
        for _ in 0..1 + rng.below(2) {
            mutate_value(&mut rng, &mut v);
        }
        let json = v.to_string();
        match read(json.clone()) {
            Ok(ast) => {
                accepted += 1;
                let text = query_to_sqq(&ast);
                let re = parse(&text).unwrap_or_else(|e| {
                    panic!("accepted JSON prints unparseable SQQ `{text}`: {e}")
                });
                assert_eq!(
                    re.to_canonical_json().unwrap(),
                    ast.to_canonical_json().unwrap(),
                    "{json}"
                );
            }
            Err(_) => rejected += 1,
        }
    }
    assert!(
        accepted >= 100 && rejected >= 100,
        "accepted={accepted} rejected={rejected}"
    );
}
