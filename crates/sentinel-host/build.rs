//! Conditional wiring (SPEC-0026 §4.4.2, §0.4): `sentinel-providers`' own cfg flags do not
//! reach downstream crates, so the host probes the same files.
//!
//! - `sentinel_has_global`: SPEC-0010 global connectors (Tiingo) are compiled.
//! - `sentinel_has_rosetta`: SPEC-0025 (`sentinel_providers::rosetta`) is compiled (M1-R).
//!
//! Directives go through `std::io::Write`, so `clippy::print_stdout` stays denied.

use std::io::Write;
use std::path::Path;

fn main() {
    let mut out = std::io::stdout().lock();
    // Watch the parent folders (they always exist), so a probe file that appears later
    // re-runs this script, and a missing one does not force a rebuild every time.
    let _ = writeln!(out, "cargo::rerun-if-changed=../sentinel-providers/src");
    let _ = writeln!(out, "cargo::rerun-if-changed=../sentinel-core/src");
    let probes = [
        (
            "sentinel_has_global",
            "../sentinel-providers/src/global/mod.rs",
        ),
        (
            "sentinel_has_rosetta",
            "../sentinel-providers/src/rosetta/mod.rs",
        ),
    ];
    for (cfg, file) in probes {
        let _ = writeln!(out, "cargo::rustc-check-cfg=cfg({cfg})");
        if Path::new(file).exists() {
            let _ = writeln!(out, "cargo::rustc-cfg={cfg}");
        }
    }
}
