//! rustfmt-only placeholder; never compiled.
//!
//! `src/lib.rs` declares `macro_intl`, `macro_us` and `prediction` behind
//! `#[cfg(sentinel_has_*)]`, each with `#[cfg_attr(any(), path = "fmt_placeholder.rs")]`.
//! `any()` is never true, so rustc never reads this file. rustfmt resolves `mod`
//! declarations without evaluating `cfg`, and uses this path only while the module's
//! own `mod.rs` does not exist yet. Delete it, with those three attributes, once all
//! three trees are on `main`.
