//! Robustness of the compiler against adversarial text (PR #82 review, findings 1–3, 7).
//!
//! Every case runs on a deliberately small-stack thread ([`SMALL_STACK`]) and must return
//! `Ok` or a spanned `Err` — never overflow the stack, never panic. The host compiles SQQ
//! in-process, so a panic or a stack overflow here would take the desktop app down.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

#[path = "fixtures/query/support.rs"]
mod support;

use std::panic::{catch_unwind, AssertUnwindSafe};

use sentinel_squant::query::error::ErrorCode;
use sentinel_squant::query::{CompiledQuery, QueryError, SqlValue};

/// Stack size of the caller thread (256 KiB, §7 fuzz criterion). The compiler must handle
/// every ≤ 16 KiB text from such a caller, in debug builds too.
const SMALL_STACK: usize = 256 * 1024;

/// Runs `f` on a fresh small-stack thread.
fn on_small_stack<T: Send + 'static>(f: impl FnOnce() -> T + Send + 'static) -> T {
    std::thread::Builder::new()
        .stack_size(SMALL_STACK)
        .spawn(f)
        .unwrap()
        .join()
        .unwrap_or_else(|_| panic!("panicked on the small-stack thread"))
}

fn compile_small(text: String) -> Result<CompiledQuery, QueryError> {
    on_small_stack(move || support::compile(&text))
}

const HEAD: &str = "universe ids(\"FIGI:BBG00SQA0A04\") | select x = ";
const TAIL: &str = " | as_of 2026-12-04T21:00:00Z adjust raw";

/// Builds `HEAD + prefix*n + core + suffix*n + TAIL` with the largest `n` under 16 KiB.
fn fill_to_limit(prefix: &str, core: &str, suffix: &str) -> String {
    let budget = 16 * 1024 - HEAD.len() - TAIL.len() - core.len();
    let n = budget / (prefix.len() + suffix.len());
    let mut s = String::with_capacity(16 * 1024);
    s.push_str(HEAD);
    for _ in 0..n {
        s.push_str(prefix);
    }
    s.push_str(core);
    for _ in 0..n {
        s.push_str(suffix);
    }
    s.push_str(TAIL);
    assert!(s.len() <= 16 * 1024, "{}", s.len());
    s
}

fn expect_too_deep(text: String) {
    let len = text.len();
    let e = compile_small(text).expect_err("deeply nested text must be rejected");
    assert_eq!(e.code, ErrorCode::QueryTooLarge, "{e}");
    assert!(e.message.contains("deeper than 64"), "{e}");
    assert!(
        e.span.start < e.span.end && (e.span.end as usize) <= len,
        "{e}"
    );
}

// ---- finding 1: parser recursion ------------------------------------------------------

#[test]
fn sixteen_kib_of_open_parens() {
    expect_too_deep(fill_to_limit("(", "1", ")"));
}

#[test]
fn sixteen_kib_of_unary_minus() {
    expect_too_deep(fill_to_limit("-", "1", ""));
}

#[test]
fn sixteen_kib_of_not() {
    expect_too_deep(fill_to_limit("not ", "true", ""));
}

#[test]
fn thousand_term_power_chain() {
    let mut s = String::from(HEAD);
    s.push('1');
    for _ in 0..1_000 {
        s.push_str(" ^ 1");
    }
    s.push_str(TAIL);
    expect_too_deep(s);
}

#[test]
fn long_left_associative_chains() {
    // Left-deep trees are as deep as the chain: 2,000 terms must be rejected, not overflow a
    // later recursive pass (type checking, cloning, dropping).
    for op in [" + 1", " * 1", " and true", " or true"] {
        let core = if op.contains("true") { "true" } else { "1" };
        let mut s = String::from(HEAD);
        s.push_str(core);
        for _ in 0..1_000 {
            s.push_str(op);
        }
        assert!(s.len() <= 16 * 1024);
        s.push_str(TAIL);
        expect_too_deep(s);
    }
}

#[test]
fn deeply_nested_calls() {
    expect_too_deep(fill_to_limit("abs(", "1", ")"));
    expect_too_deep(fill_to_limit("coalesce(1, ", "1", ")"));
    expect_too_deep(fill_to_limit("ts.avg(", "px.close", ", 5B)"));
}

#[test]
fn deeply_nested_universe_parens_and_screens() {
    let mut s = String::from("universe ");
    let n = 5_000;
    for _ in 0..n {
        s.push('(');
    }
    s.push_str("ids(\"FIGI:BBG00SQA0A04\")");
    for _ in 0..n {
        s.push(')');
    }
    s.push_str(" | select c = px.close | as_of 2026-12-04T21:00:00Z adjust raw");
    expect_too_deep(s);
    let mut s = String::from("universe ");
    for _ in 0..1_000 {
        s.push_str("screen(");
    }
    s.push_str("ids(\"FIGI:BBG00SQA0A04\")");
    for _ in 0..1_000 {
        s.push_str(", true)");
    }
    s.push_str(" | select c = px.close | as_of 2026-12-04T21:00:00Z adjust raw");
    expect_too_deep(s);
    let mut s = String::from("universe ids(\"FIGI:BBG00SQA0A04\")");
    for _ in 0..500 {
        s.push_str(" + ids(\"FIGI:BBG00SQA0B02\")");
    }
    s.push_str(" | select c = px.close | as_of 2026-12-04T21:00:00Z adjust raw");
    assert!(s.len() <= 16 * 1024);
    expect_too_deep(s);
}

#[test]
fn depth_64_is_accepted_on_the_small_stack() {
    // 60 nested parentheses and a 60-deep call chain are legal and compile.
    let mut s = String::from(HEAD);
    for _ in 0..60 {
        s.push('(');
    }
    s.push_str("px.close + 1");
    for _ in 0..60 {
        s.push(')');
    }
    s.push_str(TAIL);
    compile_small(s).unwrap();
    let mut s = String::from(HEAD);
    for _ in 0..30 {
        s.push_str("abs(");
    }
    s.push_str("ts.avg(px.close, 5B) - xs.avg(px.close)");
    for _ in 0..30 {
        s.push(')');
    }
    s.push_str(TAIL);
    compile_small(s).unwrap();
}

// ---- finding 2: as_of / dates outside the i64-ns range -------------------------------

fn as_of_query(ts: &str) -> String {
    format!("universe ids(\"FIGI:BBG00SQA0A04\") | select c = px.close | as_of {ts} adjust raw")
}

#[test]
fn unrepresentable_as_of_is_rejected_not_widened() {
    for ts in [
        "1600-01-31T00:00:00Z",
        "3000-01-01T00:00:00Z",
        "1677-09-21T00:00:00Z",
        "2262-04-11T23:47:16.854775808Z",
        "2262-04-12T00:00:00Z",
        "0001-01-01T00:00:00Z",
        "9999-12-31T23:59:59Z",
    ] {
        let t = as_of_query(ts);
        let e = compile_small(t.clone()).expect_err(ts);
        assert_eq!(e.code, ErrorCode::DateOutOfRange, "{ts}: {e}");
        let covered = &t[e.span.start as usize..e.span.end as usize];
        assert!(covered.contains(&ts[..10]), "{ts}: span `{covered}`");
    }
}

#[test]
fn as_of_at_both_range_ends_binds_its_exact_instant() {
    for (ts, ns) in [
        ("1678-06-01T00:00:00Z", -9_201_513_600_000_000_000_i64),
        ("2262-04-10T21:00:00Z", 9_223_275_600_000_000_000_i64),
    ] {
        let c = compile_small(as_of_query(ts)).unwrap_or_else(|e| panic!("{ts}: {e}"));
        assert_eq!(
            c.params[0].value,
            SqlValue::Int64(ns),
            "{ts}: $1 must be the exact as_of"
        );
        assert!(
            c.params
                .iter()
                .all(|p| p.value != SqlValue::Int64(i64::MAX)),
            "{ts}: no MAX cut-off"
        );
    }
}

#[test]
fn dates_leaving_the_range_are_errors() {
    for q in [
        "universe ids(\"FIGI:BBG00SQA0A04\") | select c = px.close | dates 1500-01-01..2024-01-01 | as_of 2024-12-31T21:00:00Z adjust raw",
        "universe ids(\"FIGI:BBG00SQA0A04\") | select c = px.close | dates 2024-01-01..2300-01-01 | as_of 2024-12-31T21:00:00Z adjust raw",
        "universe ids(\"FIGI:BBG00SQA0A04\") | select c = px.close | dates -29Y..0D | as_of 1690-01-01T00:00:00Z adjust raw",
        "universe ids(\"FIGI:BBG00SQA0A04\") | select c = ts.avg(px.close, 30Y) | as_of 1690-01-01T00:00:00Z adjust raw",
        "universe ids(\"FIGI:BBG00SQA0A04\") | where px.close.known_at > 3000-01-01T00:00:00Z | select c = px.close | as_of 2024-12-31T21:00:00Z adjust raw",
        "universe ids(\"FIGI:BBG00SQA0A04\") | where eval_date() > 9999-01-01 | select c = px.close | as_of 2024-12-31T21:00:00Z adjust raw",
    ] {
        let e = compile_small(q.to_owned()).expect_err(q);
        assert_eq!(e.code, ErrorCode::DateOutOfRange, "{q}: {e}");
        assert!((e.span.end as usize) <= q.len());
    }
}

// ---- finding 3: panicking jiff arithmetic --------------------------------------------

#[test]
fn huge_step_counts_are_errors_not_panics() {
    for expr in [
        "px.close(fill = prev(4294967295))",
        "px.close(fill = prev(7831))",
        "ts.avg(px.close, 4294967295B)",
        "ts.avg(px.close, 4294967295D)",
        "ts.avg(px.close, 4294967295M)",
        "eval_date() - 4294967295D",
        "eval_date() + 4294967295Y",
        "ts.lag(px.close, 4294967295)",
        "ts.ewm(px.return, 4294967295)",
        "fa.revenue(period = FQ, offset = -4294967295)",
        "est.eps(offset = 4294967295)",
    ] {
        let t = format!("{HEAD}{expr}{TAIL}");
        let e = compile_small(t.clone()).expect_err(expr);
        assert!((e.span.end as usize) <= t.len(), "{expr}: {e}");
    }
    for q in [
        "universe ids(\"FIGI:BBG00SQA0A04\") | select c = px.close | dates -1M..0D fill prev(4294967295) | as_of 2024-12-31T21:00:00Z adjust raw",
        "universe ids(\"FIGI:BBG00SQA0A04\") | select c = px.close | dates -4294967295D..0D | as_of 2024-12-31T21:00:00Z adjust raw",
        "universe holdings(\"ODI:fund-sq-0001\", at = -4294967295Y) | select w = member.weight | as_of 2024-12-31T21:00:00Z",
        "universe ids(\"FIGI:BBG00SQA0A04\") | select c = px.close | limit 99999999999999999999 | as_of 2024-12-31T21:00:00Z adjust raw",
    ] {
        compile_small(q.to_owned()).expect_err(q);
    }
}

#[test]
fn prev_is_capped_at_the_window_limit() {
    let e = compile_small(format!("{HEAD}px.close(fill = prev(7831)){TAIL}")).unwrap_err();
    assert_eq!(e.code, ErrorCode::InvalidInteger, "{e}");
    compile_small(format!("{HEAD}px.close(fill = prev(7830)){TAIL}")).unwrap();
}

// ---- finding 7: integer literals beyond i64 ------------------------------------------

#[test]
fn integer_literals_beyond_i64_are_rejected() {
    let t = format!("{HEAD}99999999999999999999999{TAIL}");
    let e = compile_small(t.clone()).unwrap_err();
    assert_eq!(e.code, ErrorCode::InvalidNumericLiteral, "{e}");
    assert_eq!(
        &t[e.span.start as usize..e.span.end as usize],
        "99999999999999999999999"
    );
    // Explicit decimals are still F64.
    compile_small(format!("{HEAD}px.volume > 1e23{TAIL}")).unwrap();
    compile_small(format!("{HEAD}9223372036854775807{TAIL}")).unwrap();
    let e = compile_small(format!("{HEAD}9223372036854775808{TAIL}")).unwrap_err();
    assert_eq!(e.code, ErrorCode::InvalidNumericLiteral);
}

// ---- §7 range-rule criterion -------------------------------------------------------------

#[test]
fn range_rule_criterion_cases() {
    let q = |sel: &str| format!("{HEAD}{sel}{TAIL}");
    for (text, code) in [
        (as_of_query("2262-04-12T00:00:00Z"), ErrorCode::DateOutOfRange),
        (as_of_query("1677-09-21T00:00:00Z"), ErrorCode::DateOutOfRange),
        (
            "universe ids(\"FIGI:BBG00SQA0A04\") | select c = px.close | dates 1600-01-01..2024-01-01 | as_of 2024-12-31T21:00:00Z adjust raw".to_owned(),
            ErrorCode::DateOutOfRange,
        ),
        (
            "universe ids(\"FIGI:BBG00SQA0A04\") | select c = px.close | dates -10Y..0D | as_of 1680-06-01T00:00:00Z adjust raw".to_owned(),
            ErrorCode::DateOutOfRange,
        ),
        (q("px.close(fill = prev(7831))"), ErrorCode::InvalidInteger),
        (
            "universe ids(\"FIGI:BBG00SQA0A04\") | select c = px.close | limit 20001 | as_of 2024-12-31T21:00:00Z adjust raw".to_owned(),
            ErrorCode::InvalidInteger,
        ),
        (q("ts.lag(px.close, 7831)"), ErrorCode::InvalidInteger),
        (q("xs.bucket(px.close, 1001)"), ErrorCode::InvalidInteger),
        (q("fa.revenue(period = FQ, offset = -401)"), ErrorCode::InvalidInteger),
        (q("fa.revenue(period = FQ, offset = -45..-5)"), ErrorCode::InvalidInteger),
        (q("ts.avg(px.close, 10958D)"), ErrorCode::InvalidDuration),
        (q("9223372036854775808"), ErrorCode::InvalidNumericLiteral),
    ] {
        let len = text.len();
        let e = compile_small(text.clone()).expect_err(&text);
        assert_eq!(e.code, code, "{text}: {e}");
        assert!(e.span.end as usize <= len && e.span.start < e.span.end, "{text}: {e}");
    }
    compile_small(q("px.volume > 9.3e18")).unwrap();
    compile_small(q("xs.bucket(px.close, 1000)")).unwrap();
    // 65 nested parentheses fail E400 in the parser itself; 64 are accepted by it.
    let nest = |n: usize| format!("{HEAD}{}1{}{TAIL}", "(".repeat(n), ")".repeat(n));
    let e = on_small_stack({
        let t = nest(65);
        move || sentinel_squant::query::parse(&t)
    })
    .unwrap_err();
    assert_eq!(e.code, ErrorCode::QueryTooLarge, "{e}");
    let t64 = nest(64);
    on_small_stack(move || sentinel_squant::query::parse(&t64)).unwrap();
}

// ---- stack margin of the compiler thread -----------------------------------------------

/// The deepest legal inputs compile on a thread with a quarter of
/// `COMPILER_STACK_BYTES`, calling the compiler directly (no thread hop): the dedicated
/// compiler thread has at least 4x headroom over the measured debug-build worst case.
#[test]
fn deepest_legal_inputs_fit_a_quarter_of_the_compiler_stack() {
    let quarter = sentinel_squant::query::COMPILER_STACK_BYTES / 4;
    let nested = |open: &str, core: &str, close: &str, n: usize| {
        format!("{HEAD}{}{core}{}{TAIL}", open.repeat(n), close.repeat(n))
    };
    let mut cases = vec![
        nested("(", "px.close + 1", ")", 63),
        nested("abs(", "px.close", ")", 62),
        nested("ts.avg(", "px.close", ", 5B)", 20),
        nested("ts.lag(", "xs.zscore(px.close)", ", 1)", 20),
        nested("xs.rank(", "ts.avg(px.close, 5B)", ")", 30),
        nested("coalesce(1, ", "val.ev_ebitda", ")", 60),
        nested("-", "px.close", "", 63),
        nested("not ", "px.close > 1", "", 63),
    ];
    let mut screens = String::from("universe ");
    for _ in 0..20 {
        screens.push_str("screen(");
    }
    screens.push_str("members(\"IDX:IBOV\")");
    for _ in 0..20 {
        screens.push_str(", xs.zscore(val.pe) > 0)");
    }
    screens.push_str(" | select c = px.close | as_of 2026-12-04T21:00:00Z adjust raw");
    cases.push(screens);
    let probe = support::probe_all();
    for text in cases {
        let p = probe.clone();
        let r = std::thread::Builder::new()
            .stack_size(quarter)
            .spawn(move || {
                sentinel_squant::query::compile_text_on_current_thread(&text, &p, support::root())
                    .map(|_| ())
            })
            .unwrap()
            .join()
            .unwrap_or_else(|_| panic!("panicked"));
        if let Err(e) = r {
            assert_eq!(e.code, ErrorCode::QueryTooLarge, "{e}");
        }
    }
}

// ---- fuzz-style robustness -----------------------------------------------------------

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

/// Grammar-aware fragments (tokens, adversarial numerics, edge dates) spliced into queries.
const FRAGMENTS: &[&str] = &[
    "99999999999999999999999",
    "9223372036854775807",
    "-9223372036854775808",
    "1e308",
    "1e309",
    "1.7976931348623157e308k",
    "0.0000000001",
    "4294967295",
    "4294967295B",
    "4294967296D",
    "99999Y",
    "0D",
    "-0B",
    "+1D",
    "1600-01-31T00:00:00Z",
    "3000-01-01T00:00:00Z",
    "9999-12-31",
    "0001-01-01",
    "2024-02-30",
    "1677-09-21T00:12:43Z",
    "2262-04-11T23:47:17Z",
    "1677-09-22",
    "2262-04-10",
    "FY9999",
    "0000Q1",
    "2023Q5",
    "prev(4294967295)",
    "prev(0)",
    "offset = -999999",
    "offset = 1..999999",
    "fiscal = FY0001..FY9999",
    "dates = 0001-01-01..9999-12-31",
    "at = -99999Y",
    "(((((((((((",
    ")))))",
    "- - - - - - -",
    "not not not not",
    " ^ 2 ^ 2 ^ 2 ^ 2",
    " + 1 + 1 + 1",
    "\"",
    "\\",
    "|",
    ",",
    "..",
    "=",
    "==",
    "(",
    ")",
    ".",
    "..0D",
    "ts.avg(",
    "xs.zscore(",
    "of(\"FIGI:BBG00SQBNCH5\", ",
    "let a = a | ",
    "select ",
    "| as_of ",
    " | limit 0",
    "all",
    "today",
    "nan",
    "member.weight",
    "est.eps(period = BF2, stat = std)",
    "\u{0}",
    "😀",
    "é",
];

fn mutate(rng: &mut Rng, base: &str, ops: usize) -> String {
    let mut s: Vec<char> = base.chars().collect();
    for _ in 0..ops {
        let at = rng.below(s.len() + 1);
        match rng.below(6) {
            0 => {
                let len = rng.below(12);
                let end = (at + len).min(s.len());
                s.drain(at.min(end)..end);
            }
            1 | 2 => {
                let frag = FRAGMENTS[rng.below(FRAGMENTS.len())];
                let at = at.min(s.len());
                for (k, c) in frag.chars().enumerate() {
                    s.insert(at + k, c);
                }
            }
            3 => {
                let len = rng.below(40);
                let end = (at + len).min(s.len());
                let dup: Vec<char> = s[at.min(end)..end].to_vec();
                let reps = 1 + rng.below(50);
                for _ in 0..reps {
                    for (k, c) in dup.iter().enumerate() {
                        if s.len() < 20_000 {
                            s.insert(end + k, *c);
                        }
                    }
                }
            }
            4 => {
                let depth = rng.below(200);
                let at = at.min(s.len());
                for _ in 0..depth {
                    s.insert(at, '(');
                }
                let close = (at + depth + rng.below(20)).min(s.len());
                for _ in 0..depth {
                    s.insert(close, ')');
                }
            }
            _ => {
                if !s.is_empty() {
                    let i = at.min(s.len() - 1);
                    s[i] = FRAGMENTS[rng.below(FRAGMENTS.len())]
                        .chars()
                        .next()
                        .unwrap_or(' ');
                }
            }
        }
    }
    s.into_iter().collect()
}

/// Deep constructions of 10,000 repetitions (truncated to the text limit when needed).
fn deep_case(rng: &mut Rng) -> String {
    let n = 10_000;
    match rng.below(6) {
        0 => format!("{HEAD}{}1{}{TAIL}", "(".repeat(n), ")".repeat(n)),
        1 => format!("{HEAD}{}1{TAIL}", "-".repeat(n)),
        2 => format!("{HEAD}{}true{TAIL}", "not ".repeat(n / 4)),
        3 => format!("{HEAD}{}1{}{TAIL}", "abs(".repeat(n / 4), ")".repeat(n / 4)),
        4 => format!(
            "universe {}ids(\"FIGI:BBG00SQA0A04\"){} | select c = px.close{TAIL}",
            "(".repeat(n),
            ")".repeat(n)
        ),
        _ => format!("{HEAD}1{}{TAIL}", " ^ 1".repeat(n / 4)),
    }
}

fn random_bytes(rng: &mut Rng) -> String {
    let len = rng.below(16 * 1024);
    let bytes: Vec<u8> = (0..len).map(|_| (rng.next() >> 24) as u8).collect();
    String::from_utf8_lossy(&bytes).into_owned()
}

#[test]
fn fuzzed_texts_never_panic_or_overflow() {
    let mut seeds: Vec<String> = support::reference_queries()
        .into_iter()
        .map(|(_, q)| q)
        .collect();
    seeds.extend(support::PRODUCTIONS.iter().map(|p| support::bind(p)));
    let probe = support::probe_all();
    let (ok, err) = on_small_stack(move || {
        let mut rng = Rng(0xF022_2026_1209_0082);
        let (mut ok, mut err) = (0usize, 0usize);
        for i in 0..20_000 {
            let text = match i % 10 {
                0..=4 => {
                    let base = &seeds[rng.below(seeds.len())];
                    mutate(&mut rng, base, 1)
                }
                5..=7 => {
                    let base = &seeds[rng.below(seeds.len())];
                    let ops = 2 + rng.below(4);
                    mutate(&mut rng, base, ops)
                }
                8 => deep_case(&mut rng),
                _ => random_bytes(&mut rng),
            };
            let len = text.len();
            let r = catch_unwind(AssertUnwindSafe(|| {
                let parsed = sentinel_squant::query::parse(&text);
                let compiled = sentinel_squant::query::compile_text(&text, &probe, support::root());
                (parsed.is_ok(), compiled)
            }));
            match r {
                Ok((parsed_ok, Ok(c))) => {
                    ok += 1;
                    assert!(parsed_ok && !c.sql.is_empty(), "case {i}");
                }
                Ok((_, Err(e))) => {
                    err += 1;
                    assert!(
                        e.span.start <= e.span.end && (e.span.end as usize) <= len.max(1),
                        "case {i}: span outside the input: {e}"
                    );
                }
                Err(_) => panic!("compile panicked on case {i}:\n{text}"),
            }
        }
        (ok, err)
    });
    assert_eq!(ok + err, 20_000);
    // Deterministic seed: 545 cases compile end to end (most single mutations break the
    // syntax); the floor only guards against a fuzzer that stops reaching the planner.
    assert!(
        ok >= 500 && err >= 5_000,
        "mutation mix too narrow: ok={ok} err={err}"
    );
}

// ---- named-argument parentheses parse once (no backtracking) --------------------------

/// `by = (` nested inside named arguments used to be parsed twice per level (tuple attempt,
/// then expression), i.e. 2^n work for n levels. Each level is now parsed exactly once.
#[test]
fn nested_named_argument_parentheses_parse_in_linear_time() {
    for close in ["(ref.sector, ref.country)", "ref.sector"] {
        let mut e = String::from(close);
        for _ in 0..40 {
            e = format!("xs.zscore(px.close, by = ({e}))");
        }
        let text = format!("{HEAD}{e}{TAIL}");
        let t = std::time::Instant::now();
        let r = compile_small(text);
        assert!(
            t.elapsed() < std::time::Duration::from_secs(2),
            "took {:?}",
            t.elapsed()
        );
        assert!(r.is_err(), "40 nested calls are not a valid query");
    }
    // Same parse, malformed at the innermost level (the case the fuzzer found).
    let text = format!(
        "{HEAD}{}(ref.sector, ref.country)){TAIL}",
        "xs.zscore(px.close, by = (ref.sectore(".repeat(30)
    );
    let t = std::time::Instant::now();
    assert!(compile_small(text).is_err());
    assert!(
        t.elapsed() < std::time::Duration::from_secs(2),
        "took {:?}",
        t.elapsed()
    );
}

/// A parenthesised named value followed by operators is still one expression, and a tuple
/// is still a tuple.
#[test]
fn parenthesised_named_values_keep_their_meaning() {
    use sentinel_squant::query::ast::{ExprKind, PValue};
    use sentinel_squant::query::parser::parse_expr;
    let named = |src: &str| match parse_expr(src).unwrap().kind {
        ExprKind::Call { args, .. } => args
            .into_iter()
            .find_map(|a| match a {
                sentinel_squant::query::ast::Arg::Named {
                    v: PValue::Expr { e },
                    ..
                } => Some(e),
                _ => None,
            })
            .unwrap(),
        k => panic!("{k:?}"),
    };
    assert!(matches!(
        named("xs.zscore(px.close, by = (ref.sector, ref.country))").kind,
        ExprKind::Tuple { .. }
    ));
    // Spans differ by position, so compare the canonical (span-free) JSON.
    let json = |e: &sentinel_squant::query::ast::Expr| serde_json::to_string(e).unwrap();
    for src in [
        "(px.close + 1) * 2 - (3)",
        "(px.close) ^ 2",
        "(px.close) - 1",
        "(-px.close)",
    ] {
        let e = named(&format!("ts.avg(x = {src}, w = 5B)"));
        assert_eq!(json(&e), json(&parse_expr(src).unwrap()), "{src}");
    }
}
