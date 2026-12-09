//! Test-side file walker for the SPEC-0028 §4.3.4 policy gate: finds every
//! `src/**/provider.toml`, turns it into `ManifestFacts` and runs the pure gate.
#![allow(dead_code, clippy::unwrap_used, clippy::expect_used)]

use std::path::{Path, PathBuf};

use sentinel_core::ProviderManifest;
use sentinel_providers::policy::gate::{run_gate, GateReport, ManifestFacts};
use sentinel_providers::policy::PROVIDERS_TOML;

/// `crates/sentinel-providers/`.
pub fn crate_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

fn walk(dir: &Path, out: &mut Vec<PathBuf>) {
    let mut entries: Vec<_> = std::fs::read_dir(dir)
        .unwrap()
        .map(|e| e.unwrap().path())
        .collect();
    entries.sort();
    for path in entries {
        if path.is_dir() {
            walk(&path, out);
        } else if path.file_name().is_some_and(|n| n == "provider.toml") {
            out.push(path);
        }
    }
}

/// Facts of every `src/**/provider.toml`, with paths relative to the crate root.
pub fn manifest_facts() -> Vec<ManifestFacts> {
    let root = crate_root();
    let mut paths = Vec::new();
    walk(&root.join("src"), &mut paths);
    paths
        .iter()
        .map(|p| {
            let text = std::fs::read_to_string(p).unwrap();
            let manifest = ProviderManifest::from_toml_str(&text)
                .unwrap_or_else(|e| panic!("{}: {e}", p.display()));
            let rel = p
                .strip_prefix(&root)
                .unwrap()
                .to_string_lossy()
                .into_owned();
            ManifestFacts::from_manifest(&rel, &manifest)
        })
        .collect()
}

/// Whether `tests/fixtures/<dir>` exists.
pub fn fixture_exists(dir: &str) -> bool {
    crate_root()
        .join("tests")
        .join("fixtures")
        .join(dir)
        .is_dir()
}

/// The gate over the embedded policy file and the real manifests.
pub fn run_real_gate() -> GateReport {
    run_gate(PROVIDERS_TOML, &manifest_facts(), &fixture_exists)
}
