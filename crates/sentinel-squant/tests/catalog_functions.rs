//! Function registry `squant.functions.v1` (SPEC-0015 §4.5.2, §7 [M1]).
//!
//! `SQQ_BLESS=1` rewrites `tests/fixtures/query/functions.v1.json` after review.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

#[path = "fixtures/query/support.rs"]
mod support;

use std::collections::BTreeSet;

use sentinel_squant::catalog::{self, functions_registry_json, FUNCTIONS_VERSION};
use sentinel_squant::query::typeck;

#[test]
fn registry_json_is_stable_and_matches_the_fixture() {
    let a = functions_registry_json();
    let b = functions_registry_json();
    assert!(std::ptr::eq(a, b) || a == b);
    assert!(a.len() <= 256 * 1024, "registry is {} bytes", a.len());
    let path = support::fixtures().join("functions.v1.json");
    if std::env::var("SQQ_BLESS").is_ok_and(|v| v == "1") {
        std::fs::write(&path, a).unwrap();
    }
    let want = std::fs::read_to_string(&path)
        .unwrap()
        .replace("\r\n", "\n");
    assert_eq!(
        want,
        a,
        "registry JSON differs from {} (bless after review)",
        path.display()
    );
}

#[test]
fn registry_shape() {
    let v: serde_json::Value = serde_json::from_str(functions_registry_json()).unwrap();
    assert_eq!(v["version"], FUNCTIONS_VERSION);
    assert_eq!(v["catalog_version"], catalog::CATALOG_VERSION);
    let entries = v["entries"].as_array().unwrap();
    let names: Vec<&str> = entries
        .iter()
        .map(|e| e["name"].as_str().unwrap())
        .collect();
    let mut sorted = names.clone();
    sorted.sort_unstable();
    assert_eq!(names, sorted, "entries sorted by name");
    let keys = [
        "alias_of",
        "aliases",
        "axis",
        "datasets",
        "doc",
        "examples",
        "name",
        "namespace",
        "params",
        "pit",
        "returns",
    ];
    for e in entries {
        let obj = e.as_object().unwrap();
        let got: BTreeSet<&str> = obj.keys().map(String::as_str).collect();
        assert_eq!(
            got,
            keys.iter().copied().collect::<BTreeSet<_>>(),
            "keys of {}",
            e["name"]
        );
        for p in e["params"].as_array().unwrap() {
            let pk: BTreeSet<&str> = p.as_object().unwrap().keys().map(String::as_str).collect();
            assert_eq!(
                pk,
                ["default", "doc", "name", "required", "type"]
                    .into_iter()
                    .collect()
            );
        }
        for x in e["examples"].as_array().unwrap() {
            let xk: BTreeSet<&str> = x.as_object().unwrap().keys().map(String::as_str).collect();
            assert_eq!(xk, ["doc", "sqq"].into_iter().collect());
        }
        // `aliases` is the inverse of `alias_of`.
        for a in e["aliases"].as_array().unwrap() {
            let target = entries.iter().find(|x| x["name"] == *a).unwrap();
            assert_eq!(target["alias_of"], e["name"]);
        }
    }
    // Stable key order in the serialised text (the §4.5.2 order).
    let raw = functions_registry_json();
    let at = raw.find("\"name\": \"ts.avg\"").unwrap();
    let entry = &raw[at..at + raw[at..].find("\"examples\"").unwrap()];
    let order = [
        "\"name\"",
        "\"namespace\"",
        "\"axis\"",
        "\"params\"",
        "\"returns\"",
        "\"alias_of\"",
        "\"aliases\"",
        "\"datasets\"",
        "\"pit\"",
        "\"doc\": \"Mean",
    ];
    let pos: Vec<usize> = order
        .iter()
        .map(|k| entry.find(k).unwrap_or(usize::MAX))
        .collect();
    assert!(pos.windows(2).all(|w| w[0] < w[1]), "key order {pos:?}");
    assert!(raw.starts_with(
        "{
  \"version\": \"squant.functions.v1\",
  \"catalog_version\": \"squant.fields.v1\",
  \"entries\": ["
    ));
    let ts_avg = entries.iter().find(|e| e["name"] == "ts.avg").unwrap();
    assert_eq!(ts_avg["axis"], "time");
    assert_eq!(ts_avg["returns"], "f64");
    assert_eq!(ts_avg["aliases"], serde_json::json!(["rolling_mean"]));
    assert_eq!(ts_avg["params"][1]["type"], "window");
}

#[test]
fn checker_names_equal_registry_names() {
    let registry: BTreeSet<String> = catalog::functions()
        .iter()
        .map(|f| f.name.to_owned())
        .collect();
    let checker = typeck::accepted_names();
    let only_registry: Vec<_> = registry.difference(&checker).collect();
    let only_checker: Vec<_> = checker.difference(&registry).collect();
    assert!(
        only_registry.is_empty(),
        "registry entries the checker does not implement: {only_registry:?}"
    );
    assert!(
        only_checker.is_empty(),
        "checker names missing from the registry: {only_checker:?}"
    );
    // Every non-alias function entry dispatches to an implemented builtin.
    for f in catalog::functions() {
        if matches!(
            f.axis,
            catalog::Axis::Time
                | catalog::Axis::CrossSection
                | catalog::Axis::Scalar
                | catalog::Axis::Lookup
        ) && f.alias_of.is_none()
        {
            assert!(
                typeck::builtin(f.name).is_some(),
                "{} has no implementation",
                f.name
            );
        }
    }
}

#[test]
fn every_entry_is_documented_and_every_example_compiles() {
    for f in catalog::functions() {
        assert!(!f.doc.is_empty(), "{}: doc", f.name);
        assert!(!f.pit.is_empty(), "{}: pit", f.name);
        assert!(!f.examples.is_empty(), "{}: examples", f.name);
        for ex in f.examples {
            let text = if ex.sqq.starts_with("universe ") {
                ex.sqq.to_owned()
            } else {
                support::bind(&format!(
                    "universe ids(\"FIGI:<A>\") | select x = {} | as_of T adjust raw",
                    ex.sqq
                ))
            };
            support::compile(&text)
                .unwrap_or_else(|e| panic!("example of {} does not compile: {e}\n{text}", f.name));
        }
    }
}
