//! Wiring, provenance and hygiene scans of `src/macro_intl/**` (SPEC-0033 §7).
//!
//! Every needle is built with `concat!`, so this file is scanned like every other file
//! and contains no literal needle.
#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde::Deserialize;

use super::test_support::module_dir;

/// Every file under `dir`, recursively, sorted.
fn walk(dir: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    let mut stack = vec![dir.to_path_buf()];
    while let Some(d) = stack.pop() {
        for entry in std::fs::read_dir(&d).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                stack.push(path);
            } else {
                out.push(path);
            }
        }
    }
    out.sort();
    out
}

fn rel(path: &Path) -> String {
    path.strip_prefix(module_dir())
        .unwrap()
        .to_string_lossy()
        .replace('\\', "/")
}

fn contains(haystack: &[u8], needle: &str) -> bool {
    haystack
        .windows(needle.len())
        .any(|w| w == needle.as_bytes())
}

#[test]
fn module_cfg_is_set() {
    // Evaluated at compile time: the module only builds with the PF-1 cfg set.
    const { assert!(cfg!(sentinel_has_macro_intl)) };
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct FixtureIndex {
    fixture: Vec<FixtureRow>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct FixtureRow {
    file: String,
    origin: String,
    provider: String,
    status: String,
}

#[test]
fn every_fixture_has_one_synthetic_row() {
    let dir = module_dir().join("fixtures");
    let index: FixtureIndex =
        toml::from_str(&std::fs::read_to_string(dir.join("FIXTURES.toml")).unwrap()).unwrap();
    let mut rows: BTreeMap<&str, usize> = BTreeMap::new();
    for row in &index.fixture {
        assert_eq!(row.origin, "synthetic", "{}", row.file);
        assert!(
            ["worldbank", "dbnomics", "eurostat", "oecd", "bis"].contains(&row.provider.as_str()),
            "{}",
            row.file
        );
        assert!(!row.status.is_empty(), "{}", row.file);
        *rows.entry(row.file.as_str()).or_default() += 1;
    }
    let files: Vec<String> = walk(&dir)
        .iter()
        .map(|p| {
            p.strip_prefix(&dir)
                .unwrap()
                .to_string_lossy()
                .replace('\\', "/")
        })
        .filter(|f| f != "FIXTURES.toml")
        .collect();
    assert_eq!(files.len(), 40);
    for f in &files {
        assert_eq!(rows.get(f.as_str()), Some(&1), "{f}");
    }
    assert_eq!(rows.len(), files.len(), "rows without a file");
}

#[test]
fn no_foreign_provenance_strings() {
    let needles = [
        concat!("Fin", "cept"),
        concat!("Personal", "BB"),
        concat!("global", "series"),
    ];
    let files = walk(&module_dir());
    assert!(!files.is_empty());
    for path in files {
        let bytes = std::fs::read(&path).unwrap();
        for n in needles {
            assert!(!contains(&bytes, n), "{} contains {n}", rel(&path));
        }
    }
}

#[test]
fn no_production_transport_gateway_or_clock() {
    let needles = [
        concat!("Reqwest", "Transport"),
        concat!("HttpGateway::", "new("),
        concat!("system_", "clock("),
        concat!("System", "Clock"),
        concat!("reqwest::", "Client"),
    ];
    let rs: Vec<PathBuf> = walk(&module_dir())
        .into_iter()
        .filter(|p| p.extension().is_some_and(|e| e == "rs"))
        .collect();
    assert!(rs.len() >= 25, "found only {} .rs files", rs.len());
    for path in rs {
        let bytes = std::fs::read(&path).unwrap();
        for n in needles {
            assert!(!contains(&bytes, n), "{} contains {n}", rel(&path));
        }
    }
}

#[test]
fn address_layer_names_no_other_provider_module() {
    let bytes = std::fs::read(module_dir().join("address.rs")).unwrap();
    let modules = [
        concat!("macro", "_us"),
        concat!("offi", "cial"),
        concat!("str", "eam"),
        concat!("glo", "bal"),
        concat!("roset", "ta"),
    ];
    for m in modules {
        for root in [concat!("crate", "::"), concat!("super", "::")] {
            let needle = format!("{root}{m}");
            assert!(!contains(&bytes, &needle), "address.rs contains {needle}");
        }
    }
}

#[test]
fn only_the_us_adapter_may_name_macro_us() {
    let needle = concat!("macro", "_us::");
    let cfg = concat!("sentinel_has_", "macro_us");
    // §4.2.8 printed US_ADAPTER_NOT_HERE: the adapter file must not exist.
    assert!(!module_dir().join("us_adapter.rs").exists());
    for path in walk(&module_dir()) {
        let bytes = std::fs::read(&path).unwrap();
        assert!(
            !contains(&bytes, needle),
            "{} contains {needle}",
            rel(&path)
        );
        assert!(!contains(&bytes, cfg), "{} contains {cfg}", rel(&path));
    }
}
