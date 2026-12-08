//! SPEC-0004 section 4.1: the crate builds and tests without `src/stream` / `src/global`.
#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::path::Path;

fn root() -> &'static Path {
    Path::new(env!("CARGO_MANIFEST_DIR"))
}

#[test]
fn cfg_flags_track_module_presence_so_waves_3_and_4_plug_in_without_edits() {
    // True both today (neither dir exists => both false) and once Wave 3/4 land.
    assert_eq!(
        cfg!(sentinel_has_stream),
        root().join("src/stream/mod.rs").exists()
    );
    assert_eq!(
        cfg!(sentinel_has_global),
        root().join("src/global/mod.rs").exists()
    );
}

#[test]
fn build_script_emits_the_required_directives() {
    let build = std::fs::read_to_string(root().join("build.rs")).unwrap();
    for needle in [
        "cargo::rustc-check-cfg=cfg(sentinel_has_stream)",
        "cargo::rustc-check-cfg=cfg(sentinel_has_global)",
        "cargo::rerun-if-changed=src/stream/mod.rs",
        "cargo::rerun-if-changed=src/global/mod.rs",
        "cargo::rustc-cfg=sentinel_has_stream",
        "cargo::rustc-cfg=sentinel_has_global",
    ] {
        assert!(build.contains(needle), "build.rs misses `{needle}`");
    }
    assert!(
        !build.contains("println!"),
        "build.rs must use std::io::Write"
    );
}

#[test]
fn lib_declares_conditional_modules() {
    let lib = std::fs::read_to_string(root().join("src/lib.rs"))
        .unwrap()
        .replace("\r\n", "\n");
    assert!(lib.contains("#[cfg(sentinel_has_stream)]\npub mod stream;"));
    assert!(lib.contains("#[cfg(sentinel_has_global)]\npub mod global;"));
}

#[test]
fn all_five_connector_manifests_exist_and_parse() {
    for (dir, rel) in [
        ("b3_cotahist", "src/official/b3_cotahist/provider.toml"),
        ("bcb", "src/official/bcb/provider.toml"),
        ("ibge", "src/official/ibge/provider.toml"),
        ("fred_alfred", "src/official/fred_alfred/provider.toml"),
        ("brapi", "src/brapi/provider.toml"),
    ] {
        let m = sentinel_providers::manifest::load_manifest(&root().join(rel)).unwrap();
        assert_eq!(m.id.as_str(), dir);
        assert!(!m.contract_tests.is_empty());
    }
}

#[test]
fn only_the_core_workspace_edge_exists() {
    let toml: String = std::fs::read_to_string(root().join("Cargo.toml"))
        .unwrap()
        .lines()
        .filter(|l| !l.trim_start().starts_with('#'))
        .collect::<Vec<_>>()
        .join(" ");
    for banned in [
        "sentinel-storage",
        "sentinel-squant",
        "sentinel-mcp",
        "sentinel-extract",
        "sentinel-llm",
        "tauri",
        "chrono",
    ] {
        assert!(
            !toml.contains(banned),
            "Cargo.toml must not mention `{banned}`"
        );
    }
}
