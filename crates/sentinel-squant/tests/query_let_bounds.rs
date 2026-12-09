//! `let` expansion is bounded before it grows (SPEC-0015 §4.6.12, §7 [M1] A1-r3 MF-7 (a)).
//!
//! A counting global allocator measures the peak heap growth of each compilation. It is the
//! only `unsafe` in the crate's targets and lives in this test binary only: implementing
//! `GlobalAlloc` requires an `unsafe impl`; it delegates every call to `System`.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic, unsafe_code)]

#[path = "fixtures/query/support.rs"]
mod support;

use std::alloc::{GlobalAlloc, Layout, System};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use sentinel_squant::query::ast::QueryAst;
use sentinel_squant::query::error::ErrorCode;
use sentinel_squant::query::{compile, CompileInput};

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

/// Peak heap growth (bytes) and elapsed time of `f`. Tests in this binary run serially
/// through [`SERIAL`] so the counters see one measurement at a time.
fn measure<T>(f: impl FnOnce() -> T) -> (T, usize, Duration) {
    let base = CURRENT.load(Ordering::Relaxed);
    PEAK.store(base, Ordering::Relaxed);
    let t = Instant::now();
    let out = f();
    let el = t.elapsed();
    let peak = PEAK.load(Ordering::Relaxed).saturating_sub(base);
    (out, peak, el)
}

static SERIAL: std::sync::Mutex<()> = std::sync::Mutex::new(());

const LIMIT_BYTES: usize = 16 * 1024 * 1024;
const LIMIT_TIME: Duration = Duration::from_millis(50);

fn doubling_chain(n: usize) -> String {
    let mut s = String::from("universe ids(\"FIGI:BBG00SQA0A04\") | let a0 = px.close");
    for i in 1..=n {
        s.push_str(&format!(" | let a{i} = a{} + a{}", i - 1, i - 1));
    }
    s.push_str(&format!(
        " | select x = a{n} | as_of 2026-12-04T21:00:00Z adjust raw"
    ));
    s
}

#[test]
fn doubling_chain_of_32_fails_fast_without_expanding() {
    let _g = SERIAL
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    // 32 bindings (`a0` .. `a31`, the §4.6.12 maximum), each doubling the previous one.
    let text = doubling_chain(31);
    assert!(text.len() <= 16 * 1024);
    // Warm the compiler (catalog, registry) outside the measurement.
    let _ = support::compile(&doubling_chain(3));
    let (r, peak, el) = measure(|| support::compile(&text));
    let e = r.expect_err("a 2^33-node expansion must be rejected");
    assert_eq!(e.code, ErrorCode::QueryTooLarge, "{e}");
    let covered = &text[e.span.start as usize..e.span.end as usize];
    assert!(
        covered.starts_with('a') || covered.contains("let"),
        "span `{covered}` is not a binding or reference"
    );
    // a13 is the first binding above 20,000 nodes (2^15 - 1 = 32,767).
    assert!(
        text[..e.span.end as usize].contains("let a14")
            || text[..e.span.end as usize].contains("let a13"),
        "{e}"
    );
    assert!(el < LIMIT_TIME, "took {el:?}");
    assert!(peak < LIMIT_BYTES, "peak allocation {peak} bytes");
}

#[test]
fn doubling_chain_as_ast_json_fails_the_same_way() {
    let _g = SERIAL
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    // The raw parser (no validation) builds the AST that a sandbox would send as JSON.
    let json = sentinel_squant::query::parser::parse(&doubling_chain(31))
        .unwrap()
        .to_canonical_json()
        .unwrap();
    let probe = support::probe_all();
    let (r, peak, el) = measure(|| {
        let ast = QueryAst::from_json(&json)?;
        compile(CompileInput {
            ast: &ast,
            datasets: &probe,
            parquet_root: support::root(),
        })
    });
    let e = r.expect_err("the JSON path must reject the doubling chain");
    assert_eq!(e.code, ErrorCode::QueryTooLarge, "{e}");
    assert!(el < LIMIT_TIME, "took {el:?}");
    assert!(peak < LIMIT_BYTES, "peak allocation {peak} bytes");
}

/// Builds an expression of exactly `n` nodes from the bindings `a0..a13` (`size(a_k) = 2^(k+1) - 1`).
fn exact(n: u64) -> String {
    match n {
        1 => return "px.close".to_owned(),
        // `Neg(Name)`: unary minus folds only numeric literals.
        2 => return "-px.close".to_owned(),
        _ => {}
    }
    let mut k = 13usize;
    while k > 0 && ((1u64 << (k + 1)) - 1) + 2 > n {
        k -= 1;
    }
    let size = (1u64 << (k + 1)) - 1;
    format!("a{k} + ({})", exact(n - size - 1))
}

#[test]
fn expansion_of_exactly_twenty_thousand_nodes_compiles() {
    let _g = SERIAL
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let mut s = String::from("universe ids(\"FIGI:BBG00SQA0A04\") | let a0 = px.close");
    for i in 1..=13 {
        s.push_str(&format!(" | let a{i} = a{} + a{}", i - 1, i - 1));
    }
    let ok = format!(
        "{s} | select x = {} | as_of 2026-12-04T21:00:00Z adjust raw",
        exact(20_000)
    );
    support::compile(&ok).unwrap_or_else(|e| panic!("20,000 nodes must compile: {e}"));
    let over = format!(
        "{s} | select x = {} | as_of 2026-12-04T21:00:00Z adjust raw",
        exact(20_001)
    );
    assert_eq!(
        support::compile(&over).unwrap_err().code,
        ErrorCode::QueryTooLarge
    );
}

#[test]
fn a_thirty_third_binding_fails_the_binding_cap_before_any_expansion() {
    let _g = SERIAL
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let text = doubling_chain(32);
    let (r, peak, el) = measure(|| support::compile(&text));
    let e = r.expect_err("33 bindings exceed the cap of 32");
    assert_eq!(e.code, ErrorCode::QueryTooLarge, "{e}");
    assert!(e.message.contains("32 `let` bindings"), "{e}");
    assert!(el < LIMIT_TIME && peak < LIMIT_BYTES, "{el:?} {peak}");
}
