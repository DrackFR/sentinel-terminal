//! SPEC-0028 §4.3.4 policy gate: the real policy file against every
//! `src/**/provider.toml`, plus one negative fixture per rule.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::print_stdout)]

mod policy_support;

use sentinel_core::{UseClass, PERSONAL_USE_PROVIDERS};
use sentinel_providers::policy::gate::{
    classify_rule9, run_gate, GateReport, ManifestFacts, Rule9, PENDING_TREES,
};

/// Known conflicts between read-only manifests (or unreadable terms pages) and the
/// normative policy rows. They are left for an Architect decision, not silenced:
/// each pair must still fail, so a fixed conflict has to be removed from this list.
const ARCHITECT_PENDING: &[(&str, u8)] = &[
    ("b3_cotahist", 3),
    ("binance", 3),
    ("brapi", 3),
    ("hyperliquid", 3),
    ("ibge", 5),
    ("kalshi", 3),
    ("polymarket", 3),
];

#[test]
fn policy_gate() {
    let report = policy_support::run_real_gate();
    for id in &report.pending {
        println!("POLICY_PENDING {id}");
    }
    let mut unexpected = Vec::new();
    for v in &report.violations {
        if ARCHITECT_PENDING.contains(&(v.id.as_str(), v.rule)) {
            println!("POLICY_CONFLICT {} rule {}: {}", v.id, v.rule, v.message);
        } else {
            unexpected.push(v.message.clone());
        }
    }
    assert!(
        unexpected.is_empty(),
        "policy gate failures:\n{}",
        unexpected.join("\n")
    );
    for (id, rule) in ARCHITECT_PENDING {
        assert!(
            report
                .violations
                .iter()
                .any(|v| v.id == *id && v.rule == *rule),
            "stale ARCHITECT_PENDING entry ({id}, rule {rule}): it no longer fails"
        );
    }
    let mut personal_ids: Vec<String> = policy_support::manifest_facts()
        .into_iter()
        .filter(|m| m.use_class == UseClass::PersonalUse)
        .map(|m| m.id)
        .collect();
    personal_ids.sort();
    let mut core_ids: Vec<String> = PERSONAL_USE_PROVIDERS
        .iter()
        .map(|s| (*s).to_owned())
        .collect();
    core_ids.sort();
    assert_eq!(
        personal_ids, core_ids,
        "sentinel_core::PERSONAL_USE_PROVIDERS must match all personal_use manifests"
    );
}

// ------------------------------------------------------------------ negative fixtures

const BASE: &str = r#"
[providers.demo]
tos_class = "open_data"
export_class = "personal_use"
licence = "LicenseRef-Demo"
ai_exposure = "never"
terms_url = "https://demo.test/terms"
verified_at = 2026-12-08
fetch_mode = "automatic"
canary_gap = "none yet"
fixtures_gap = "none yet"
"#;

fn facts(id: &str, rel_path: &str) -> ManifestFacts {
    ManifestFacts {
        id: id.to_owned(),
        rel_path: rel_path.to_owned(),
        commercial_redistribution_allowed: false,
        use_class: UseClass::Standard,
        has_rate_limit: true,
    }
}

fn demo() -> ManifestFacts {
    facts("demo", "src/official/demo/provider.toml")
}

fn gate(policy: &str, manifests: &[ManifestFacts]) -> GateReport {
    run_gate(policy, manifests, &|dir| dir == "present")
}

fn with(lines: &str) -> String {
    format!("{BASE}{lines}\n")
}

fn without(field: &str) -> String {
    BASE.lines()
        .filter(|l| !l.starts_with(&format!("{field} ")))
        .collect::<Vec<_>>()
        .join("\n")
}

/// Asserts that `report` fails rule `rule` for `id` and names both in the message.
fn assert_fails(report: &GateReport, id: &str, rule: u8) {
    let hit = report
        .violations
        .iter()
        .find(|v| v.id == id && v.rule == rule)
        .unwrap_or_else(|| panic!("expected rule {rule} for {id}: {:?}", report.violations));
    assert!(
        hit.message
            .starts_with(&format!("policy rule {rule}: provider `{id}`")),
        "{}",
        hit.message
    );
}

#[test]
fn policy_gate_base_fixture_is_clean() {
    let report = gate(BASE, &[demo()]);
    assert!(report.violations.is_empty(), "{:?}", report.violations);
    assert!(report.pending.is_empty());
}

#[test]
fn policy_gate_negative_rule1() {
    let report = gate(
        BASE,
        &[demo(), facts("orphan", "src/global/orphan/provider.toml")],
    );
    assert_fails(&report, "orphan", 1);
}

#[test]
fn policy_gate_negative_rule2() {
    // Conditional field: attribution_required without attribution.
    let policy = BASE.replace(
        "export_class = \"personal_use\"",
        "export_class = \"attribution_required\"",
    );
    assert_fails(&gate(&policy, &[demo()]), "demo", 2);
    // Missing mandatory field.
    assert_fails(&gate(&without("licence"), &[demo()]), "demo", 2);
    // Unknown field.
    assert_fails(&gate(&with("vibes = true"), &[demo()]), "demo", 2);
    // Bad enum value.
    let bad = BASE.replace("fetch_mode = \"automatic\"", "fetch_mode = \"sometimes\"");
    assert_fails(&gate(&bad, &[demo()]), "demo", 2);
}

#[test]
fn policy_gate_negative_rule3() {
    let mut m = demo();
    m.commercial_redistribution_allowed = true;
    assert_fails(&gate(BASE, &[m]), "demo", 3);
    let allowed = BASE.replace(
        "export_class = \"personal_use\"",
        "export_class = \"allowed\"",
    );
    assert_fails(&gate(&allowed, &[demo()]), "demo", 3);
}

#[test]
fn policy_gate_negative_rule4() {
    let policy = BASE.replace(
        "fetch_mode = \"automatic\"",
        "fetch_mode = \"opt_in_download\"\ndefault_enabled = true",
    );
    assert_fails(&gate(&policy, &[demo()]), "demo", 4);
}

#[test]
fn policy_gate_negative_rule5() {
    let policy = BASE
        .replace("ai_exposure = \"never\"", "ai_exposure = \"open\"")
        .replace("verified_at = 2026-12-08", "unverified = [\"ai_exposure\"]");
    assert_fails(&gate(&policy, &[demo()]), "demo", 5);
}

#[test]
fn policy_gate_negative_rule6() {
    assert_fails(&gate(&without("verified_at"), &[demo()]), "demo", 6);
}

#[test]
fn policy_gate_negative_rule7() {
    assert_fails(&gate(&with("canary = \"demo_ping\""), &[demo()]), "demo", 7);
    assert_fails(&gate(&without("fixtures_gap"), &[demo()]), "demo", 7);
}

#[test]
fn policy_gate_negative_rule8() {
    let missing = without("fixtures_gap") + "\nfixtures = \"absent\"\n";
    assert_fails(&gate(&missing, &[demo()]), "demo", 8);
    let present = without("fixtures_gap") + "\nfixtures = \"present\"\n";
    assert!(gate(&present, &[demo()]).violations.is_empty());
}

#[test]
fn policy_gate_negative_rule9() {
    // implemented = true without a manifest.
    assert_fails(&gate(BASE, &[]), "demo", 9);
    // implemented = false outside the pending trees.
    let unimplemented = with("implemented = false");
    assert_fails(&gate(&unimplemented, &[demo()]), "demo", 9);
    // ... but pending inside one.
    let report = gate(
        &unimplemented,
        &[facts("demo", "src/stream/demo/provider.toml")],
    );
    assert!(report.violations.is_empty(), "{:?}", report.violations);
    assert_eq!(report.pending, ["demo"]);
}

#[test]
fn policy_gate_negative_rule10() {
    let mut m = demo();
    m.has_rate_limit = false;
    assert_fails(&gate(BASE, &[m.clone()]), "demo", 10);
    let limited = with(
        "\n[[providers.demo.limits]]\ncredential = \"none\"\nmax = 1\nper_s = 1\nunit = \"request\"",
    );
    assert!(gate(&limited, &[m]).violations.is_empty());
}

#[test]
fn policy_gate_rule9_pending_trees() {
    assert_eq!(
        PENDING_TREES,
        [
            "src/stream/",
            "src/rosetta/",
            "src/macro_intl/",
            "src/macro_us/"
        ]
    );
    let row = |implemented: bool| {
        BASE.replace("[providers.demo]", "[providers.x]")
            + &format!(
                "implemented = {implemented}
"
            )
    };
    let pending = ["stream", "rosetta", "macro_intl", "macro_us"];
    let failing = ["prediction", "official"];
    for tree in pending.iter().chain(&failing) {
        let path = format!("src/{tree}/x/provider.toml");
        let is_pending = pending.contains(tree);
        // The pure classification, with either separator.
        let want = if is_pending {
            Rule9::Pending
        } else {
            Rule9::Failure
        };
        assert_eq!(classify_rule9(&path, false), want, "{path}");
        assert_eq!(
            classify_rule9(&path.replace('/', "\\"), false),
            want,
            "{path}"
        );
        assert_eq!(classify_rule9(&path, true), Rule9::Ok, "{path}");
        // The gate on a synthetic manifest `x`.
        let report = gate(&row(false), &[facts("x", &path)]);
        if is_pending {
            assert!(
                report.violations.is_empty(),
                "{path}: {:?}",
                report.violations
            );
            assert_eq!(report.pending, ["x"], "{path}: POLICY_PENDING x");
        } else {
            assert!(report.pending.is_empty(), "{path}");
            assert_fails(&report, "x", 9);
        }
        let report = gate(&row(true), &[facts("x", &path)]);
        assert!(report.pending.is_empty(), "{path}");
        assert!(
            report.violations.iter().all(|v| v.rule != 9),
            "{path}: {:?}",
            report.violations
        );
    }
    // A look-alike prefix is not a pending tree.
    assert_eq!(
        classify_rule9("src/streamer/x/provider.toml", false),
        Rule9::Failure
    );
}

#[test]
fn policy_gate_personal_use_invariants() {
    let mut m = demo();
    m.use_class = UseClass::PersonalUse;
    // Mismatch between manifest use_class and providers.toml tos_class fails rule 3,
    // and automatic fetch_mode fails rule 4.
    let bad = gate(BASE, &[m.clone()]);
    assert_fails(&bad, "demo", 3);
    assert_fails(&bad, "demo", 4);

    let ok_policy = BASE
        .replace("tos_class = \"open_data\"", "tos_class = \"personal_use\"")
        .replace(
            "fetch_mode = \"automatic\"",
            "fetch_mode = \"opt_in_download\"\ndefault_enabled = false",
        );
    let good = gate(&ok_policy, &[m.clone()]);
    assert!(good.violations.is_empty(), "{:?}", good.violations);

    let enabled_by_default = ok_policy.replace("default_enabled = false", "default_enabled = true");
    assert_fails(&gate(&enabled_by_default, &[m]), "demo", 4);
}
