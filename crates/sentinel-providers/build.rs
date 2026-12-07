//! Conditional module wiring for Waves 3 and 4 (SPEC-0004 section 4.1).
//!
//! Directives are written through `std::io::Write` so `clippy::print_stdout`
//! stays denied without any `#[allow]`.

use std::io::Write;
use std::path::Path;

fn main() {
    let mut out = std::io::stdout().lock();
    let _ = writeln!(out, "cargo::rustc-check-cfg=cfg(sentinel_has_stream)");
    let _ = writeln!(out, "cargo::rustc-check-cfg=cfg(sentinel_has_global)");
    let _ = writeln!(out, "cargo::rerun-if-changed=src/stream/mod.rs");
    let _ = writeln!(out, "cargo::rerun-if-changed=src/global/mod.rs");
    if Path::new("src/stream/mod.rs").exists() {
        let _ = writeln!(out, "cargo::rustc-cfg=sentinel_has_stream");
    }
    if Path::new("src/global/mod.rs").exists() {
        let _ = writeln!(out, "cargo::rustc-cfg=sentinel_has_global");
    }
}
