//! Conditional module wiring for Waves 3 and 4 (SPEC-0004 section 4.1), plus the
//! SPEC-0033 PF-1, SPEC-0034 P1 and SPEC-0036 P1 pre-flight hooks.
//!
//! Directives are written through `std::io::Write` so `clippy::print_stdout`
//! stays denied without any `#[allow]`.

use std::io::Write;
use std::path::Path;

fn main() {
    let mut out = std::io::stdout().lock();
    let _ = writeln!(out, "cargo::rustc-check-cfg=cfg(sentinel_has_stream)");
    let _ = writeln!(out, "cargo::rustc-check-cfg=cfg(sentinel_has_global)");
    let _ = writeln!(out, "cargo::rustc-check-cfg=cfg(sentinel_has_macro_intl)");
    let _ = writeln!(out, "cargo::rustc-check-cfg=cfg(sentinel_has_macro_us)");
    let _ = writeln!(out, "cargo::rustc-check-cfg=cfg(sentinel_has_prediction)");
    let _ = writeln!(out, "cargo::rustc-check-cfg=cfg(sentinel_has_rosetta)");
    let _ = writeln!(out, "cargo::rerun-if-changed=src/stream/mod.rs");
    let _ = writeln!(out, "cargo::rerun-if-changed=src/global/mod.rs");
    let _ = writeln!(out, "cargo::rerun-if-changed=src/macro_intl/mod.rs");
    let _ = writeln!(out, "cargo::rerun-if-changed=src/macro_us/mod.rs");
    let _ = writeln!(out, "cargo::rerun-if-changed=src/prediction/mod.rs");
    let _ = writeln!(out, "cargo::rerun-if-changed=src/rosetta/mod.rs");
    if Path::new("src/stream/mod.rs").exists() {
        let _ = writeln!(out, "cargo::rustc-cfg=sentinel_has_stream");
    }
    if Path::new("src/global/mod.rs").exists() {
        let _ = writeln!(out, "cargo::rustc-cfg=sentinel_has_global");
    }
    if Path::new("src/macro_intl/mod.rs").exists() {
        let _ = writeln!(out, "cargo::rustc-cfg=sentinel_has_macro_intl");
    }
    if Path::new("src/macro_us/mod.rs").exists() {
        let _ = writeln!(out, "cargo::rustc-cfg=sentinel_has_macro_us");
    }
    if Path::new("src/prediction/mod.rs").exists() {
        let _ = writeln!(out, "cargo::rustc-cfg=sentinel_has_prediction");
    }
    if Path::new("src/rosetta/mod.rs").exists() {
        let _ = writeln!(out, "cargo::rustc-cfg=sentinel_has_rosetta");
    }
}
