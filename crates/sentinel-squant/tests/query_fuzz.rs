//! No-panic fuzz of the text and AST-JSON entry points (SPEC-0015 §7 [M1]; PR #82 review
//! round 2, N9): every case runs from a caller thread with a 256 KiB stack, must return
//! `Ok` or a `QueryError` with an in-bounds span, and must stay within a per-case wall-time
//! and allocation budget (counting allocator), so the next super-linear path fails this test
//! instead of hanging. Besides byte-level mutations of the reference queries and
//! productions, structured generators produce `let` chains (doubling, negation, forward
//! references), nested `ts.diff` / `ts.pct_change` / `ts.ret` / `ts.lag`, repeated `where`
//! on bindings, nested `screen`s, large `in` lists and wide `select`s.
//!
//! The counting allocator is the only `unsafe` here (`unsafe impl GlobalAlloc` forwarding
//! every call to `System`).
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic, unsafe_code)]

#[path = "fixtures/query/support.rs"]
mod support;

use std::alloc::{GlobalAlloc, Layout, System};
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use sentinel_squant::query::ast::QueryAst;
use sentinel_squant::query::{compile, parse, CompileInput, CompiledQuery, QueryError};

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

/// The two fuzzers run one at a time so each case's allocation peak is its own.
static SERIAL: Mutex<()> = Mutex::new(());

/// Per-case budgets (debug build).
const CASE_TIME: Duration = Duration::from_secs(3);
const CASE_ALLOC: usize = 160 * 1024 * 1024;

const SMALL_STACK: usize = 256 * 1024;
const HEAD: &str = "universe ids(\"FIGI:BBG00SQA0A04\") | select x = ";
const TAIL: &str = " | as_of 2026-12-04T21:00:00Z adjust raw";

fn on_small_stack<T: Send + 'static>(f: impl FnOnce() -> T + Send + 'static) -> T {
    std::thread::Builder::new()
        .stack_size(SMALL_STACK)
        .spawn(f)
        .unwrap()
        .join()
        .unwrap_or_else(|_| panic!("panicked on the small-stack thread"))
}

/// Runs one case and checks its time and allocation budget.
fn bounded<T>(label: &str, input: &str, f: impl FnOnce() -> T) -> T {
    let base = CURRENT.load(Ordering::Relaxed);
    PEAK.store(base, Ordering::Relaxed);
    let t = Instant::now();
    let out = catch_unwind(AssertUnwindSafe(f)).unwrap_or_else(|_| {
        panic!(
            "{label} panicked:\n{}",
            input.chars().take(400).collect::<String>()
        )
    });
    let el = t.elapsed();
    let peak = PEAK.load(Ordering::Relaxed).saturating_sub(base);
    assert!(
        el < CASE_TIME && peak < CASE_ALLOC,
        "{label}: {el:?}, {peak} bytes for\n{}",
        input.chars().take(400).collect::<String>()
    );
    out
}

// ---- text generators ---------------------------------------------------------------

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

/// Structured hostile shapes (N9): the constructs the review found super-linear paths in.
fn structured(rng: &mut Rng) -> String {
    let id = "universe ids(\"FIGI:BBG00SQA0A04\")";
    match rng.below(8) {
        0 => {
            // Doubling `let` chain of random length (up to 40 bindings).
            let n = 1 + rng.below(40);
            let mut s = format!("{id} | let a0 = px.close");
            for i in 1..=n {
                s.push_str(&format!(" | let a{i} = a{} + a{}", i - 1, i - 1));
            }
            format!("{s} | select x = a{n}{TAIL}")
        }
        1 => {
            // Negation chains between bindings (forward references), up to 120 bindings.
            let n = 1 + rng.below(120);
            let m = rng.below(70);
            let mut s = String::from(id);
            for i in 0..n {
                s.push_str(&format!(" | let b{i} = {}b{}", "-".repeat(m), i + 1));
            }
            format!("{s} | let b{n} = px.close | select x = b0{TAIL}")
        }
        2 => {
            // Nested step functions, mixed kinds and step sizes, up to 70 levels.
            let n = rng.below(70);
            let mut e = String::from("px.close");
            for _ in 0..n {
                e = match rng.below(4) {
                    0 => format!("ts.diff({e}, {})", 1 + rng.below(3)),
                    1 => format!("ts.pct_change({e})"),
                    2 => format!("ts.ret({}, {e})", 1 + rng.below(3)),
                    _ => format!("ts.lag({e}, {})", 1 + rng.below(3)),
                };
            }
            format!("{id} | where {e} > 0 | select x = px.close{TAIL}")
        }
        3 => {
            // Repeated `where` on a large binding.
            let k = rng.below(15);
            let mut s = format!("{id} | let a0 = px.close");
            for i in 1..=k {
                s.push_str(&format!(" | let a{i} = a{} + a{}", i - 1, i - 1));
            }
            for _ in 0..1 + rng.below(200) {
                s.push_str(&format!(" | where a{k} > 0"));
            }
            format!("{s} | select x = px.close{TAIL}")
        }
        4 => {
            // Nested screens over a binding.
            let k = rng.below(15);
            let n = 1 + rng.below(70);
            let mut lets = String::from(" | let a0 = px.close");
            for i in 1..=k {
                lets.push_str(&format!(" | let a{i} = a{} + a{}", i - 1, i - 1));
            }
            format!(
                "universe {}ids(\"FIGI:BBG00SQA0A04\"){}{lets} | select x = px.close{TAIL}",
                "screen(".repeat(n),
                format!(", a{k} > 0)").repeat(n)
            )
        }
        5 => {
            // Large `in` lists.
            let n = rng.below(1_400);
            let list: Vec<String> = (0..n).map(|i| i.to_string()).collect();
            format!("{HEAD}px.volume in ({}){TAIL}", list.join(", "))
        }
        6 => {
            // Wide selects of repeated bindings.
            let n = 1 + rng.below(80);
            let items: Vec<String> = (0..n).map(|i| format!("x{i} = a")).collect();
            format!(
                "{id} | let a = ts.avg(px.close, 5B) + xs.zscore(px.close) | select {}{TAIL}",
                items.join(", ")
            )
        }
        _ => {
            // Weekday shifts and fills nested.
            let n = rng.below(70);
            let mut e = String::from("eval_date()");
            for _ in 0..n {
                e = format!("({e} + {}B)", 1 + rng.below(5));
            }
            format!("{HEAD}year({e}){TAIL}")
        }
    }
}

#[test]
fn fuzzed_texts_never_panic_or_overflow() {
    let _g = SERIAL
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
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
                0..=3 => {
                    let base = &seeds[rng.below(seeds.len())];
                    mutate(&mut rng, base, 1)
                }
                4..=5 => {
                    let base = &seeds[rng.below(seeds.len())];
                    let ops = 2 + rng.below(4);
                    mutate(&mut rng, base, ops)
                }
                6..=7 => structured(&mut rng),
                8 => deep_case(&mut rng),
                _ => random_bytes(&mut rng),
            };
            let len = text.len();
            let r: Result<CompiledQuery, QueryError> =
                bounded(&format!("text case {i}"), &text, || {
                    let _ = parse(&text);
                    sentinel_squant::query::compile_text(&text, &probe, support::root())
                });
            match r {
                Ok(c) => {
                    ok += 1;
                    assert!(!c.sql.is_empty(), "case {i}");
                }
                Err(e) => {
                    err += 1;
                    assert!(
                        e.span.start <= e.span.end && (e.span.end as usize) <= len.max(1),
                        "case {i}: span outside the input: {e}"
                    );
                }
            }
        }
        (ok, err)
    });
    assert_eq!(ok + err, 20_000);
    // The floor only guards against a fuzzer that stops reaching the planner.
    assert!(
        ok >= 1_000 && err >= 5_000,
        "mutation mix too narrow: ok={ok} err={err}"
    );
}

/// Structured AST-JSON documents: `let` chains and wide lists that the text grammar's own
/// limits would cap, built directly as JSON.
fn structured_json(rng: &mut Rng) -> String {
    let n = 1 + rng.below(3_000);
    match rng.below(3) {
        0 => {
            let lets: Vec<String> = (0..n)
                .map(|i| format!("{{\"name\":\"a{i}\",\"expr\":{{\"k\":\"neg\",\"e\":{{\"k\":\"name\",\"v\":\"a{}\"}}}}}}", i + 1))
                .collect();
            format!("{{\"version\":\"squant.query.ast.v1\",\"universe\":{{\"u\":\"ids\",\"ids\":[\"FIGI:BBG00SQA0A04\"]}},\"lets\":[{}],\"wheres\":[],\"select\":[{{\"alias\":\"x\",\"expr\":{{\"k\":\"name\",\"v\":\"a0\"}}}}],\"group_by\":null,\"dates\":null,\"as_of\":{{\"ts\":\"2026-12-04T21:00:00Z\",\"pit\":\"rolling\",\"adjust\":\"raw\",\"currency\":null}},\"order\":null,\"limit\":null,\"shape\":\"long\",\"options\":{{\"nulls\":null,\"sort\":null,\"date_format\":null,\"scale\":null,\"addcols\":null}}}}", lets.join(","))
        }
        1 => {
            let list: Vec<String> = (0..n)
                .map(|i| format!("{{\"k\":\"int\",\"v\":{i}}}"))
                .collect();
            format!("{{\"version\":\"squant.query.ast.v1\",\"universe\":{{\"u\":\"ids\",\"ids\":[\"FIGI:BBG00SQA0A04\"]}},\"lets\":[],\"wheres\":[],\"select\":[{{\"alias\":\"x\",\"expr\":{{\"k\":\"in\",\"e\":{{\"k\":\"name\",\"v\":\"px.volume\"}},\"list\":[{}],\"neg\":false}}}}],\"group_by\":null,\"dates\":null,\"as_of\":{{\"ts\":\"2026-12-04T21:00:00Z\",\"pit\":\"rolling\",\"adjust\":\"raw\",\"currency\":null}},\"order\":null,\"limit\":null,\"shape\":\"long\",\"options\":{{\"nulls\":null,\"sort\":null,\"date_format\":null,\"scale\":null,\"addcols\":null}}}}", list.join(","))
        }
        _ => {
            let items: Vec<String> = (0..n.min(200))
                .map(|i| {
                    format!("{{\"alias\":\"x{i}\",\"expr\":{{\"k\":\"name\",\"v\":\"px.close\"}}}}")
                })
                .collect();
            format!("{{\"version\":\"squant.query.ast.v1\",\"universe\":{{\"u\":\"ids\",\"ids\":[\"FIGI:BBG00SQA0A04\"]}},\"lets\":[],\"wheres\":[],\"select\":[{}],\"group_by\":null,\"dates\":null,\"as_of\":{{\"ts\":\"2026-12-04T21:00:00Z\",\"pit\":\"rolling\",\"adjust\":\"raw\",\"currency\":null}},\"order\":null,\"limit\":null,\"shape\":\"long\",\"options\":{{\"nulls\":null,\"sort\":null,\"date_format\":null,\"scale\":null,\"addcols\":null}}}}", items.join(","))
        }
    }
}

#[test]
fn fuzzed_ast_json_never_panics_or_overflows() {
    let _g = SERIAL
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let seeds: Vec<String> = support::reference_queries()
        .into_iter()
        .map(|(_, q)| parse(&q).unwrap().to_canonical_json().unwrap())
        .collect();
    let probe = support::probe_all();
    let (ok, err) = on_small_stack(move || {
        let mut rng = Rng(0xA57_2026_1209_0421);
        let (mut ok, mut err) = (0usize, 0usize);
        for i in 0..5_000 {
            let json = match i % 5 {
                3 => structured_json(&mut rng),
                4 => generated_json(&mut rng),
                _ => {
                    let base = &seeds[rng.below(seeds.len())];
                    mutate_json(&mut rng, base)
                }
            };
            let len = json.len();
            let r = bounded(&format!("AST JSON case {i}"), &json, || {
                let ast = QueryAst::from_json(&json)?;
                compile(CompileInput {
                    ast: &ast,
                    datasets: &probe,
                    parquet_root: support::root(),
                })
            });
            match r {
                Ok(_) => ok += 1,
                Err(e) => {
                    err += 1;
                    assert!(
                        e.span.start <= e.span.end && e.span.end as usize <= len.max(1) + 1,
                        "case {i}: {e}"
                    );
                }
            }
        }
        (ok, err)
    });
    assert_eq!(ok + err, 5_000);
    assert!(err >= 1_000, "ok={ok} err={err}");
}

// ---- AST JSON generators -------------------------------------------------------------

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

fn mutate_json(rng: &mut Rng, base: &str) -> String {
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

fn generated_json(rng: &mut Rng) -> String {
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
