//! SPEC-0034 bench stub (Architect pre-flight P3).
//!
//! A no-op criterion bench that compiles whether or not `src/macro_us/` exists. It
//! names nothing of `macro_us`; SPEC-0034 replaces this body and gates every
//! `macro_us` reference behind `#[cfg(sentinel_has_macro_us)]`.

use criterion::{criterion_group, criterion_main, Criterion};

fn macro_us_noop(c: &mut Criterion) {
    c.bench_function("macro_us_noop", |b| b.iter(|| std::hint::black_box(0_u64)));
}

criterion_group!(benches, macro_us_noop);
criterion_main!(benches);
