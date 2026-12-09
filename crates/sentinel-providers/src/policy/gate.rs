//! Pure checks of the policy gate (SPEC-0028 §4.3.4).
//!
//! The `policy_gate` test globs every `src/**/provider.toml`, turns each into
//! [`ManifestFacts`] and calls [`run_gate`] on the embedded `providers.toml`. Nothing
//! here touches the file system: fixture-directory existence (rule 8) is a callback.
//! Every [`Violation`] message names the provider id and the rule number.

use sentinel_core::{ProviderManifest, UseClass};

use super::{AiExposure, ExportClass, FetchMode, PolicyRow, TosClass};

/// Trees whose manifests may still have an `implemented = false` row (rule 9;
/// Amendment A4 item 3). `src/prediction/**` is deliberately absent.
pub const PENDING_TREES: [&str; 4] = [
    "src/stream/",
    "src/rosetta/",
    "src/macro_intl/",
    "src/macro_us/",
];

/// What the gate needs to know about one `provider.toml`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ManifestFacts {
    /// Manifest `id`.
    pub id: String,
    /// Path relative to `crates/sentinel-providers/`, e.g. `src/global/cvm/provider.toml`.
    pub rel_path: String,
    /// `commercial_redistribution_allowed`.
    pub commercial_redistribution_allowed: bool,
    /// `use_class` (`standard` or `personal_use`).
    pub use_class: UseClass,
    /// Whether the manifest has a `[rate_limit]` table.
    pub has_rate_limit: bool,
}

impl ManifestFacts {
    /// Facts of a parsed manifest (a parsed manifest always has `[rate_limit]`).
    #[must_use]
    pub fn from_manifest(rel_path: &str, manifest: &ProviderManifest) -> Self {
        Self {
            id: manifest.id.as_str().to_owned(),
            rel_path: normalize(rel_path),
            commercial_redistribution_allowed: manifest.commercial_redistribution_allowed,
            use_class: manifest.use_class,
            has_rate_limit: true,
        }
    }
}

/// Rule-9 classification of one manifest (Amendment A4 item 3).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Rule9 {
    /// `implemented = false` under a pending tree: print `POLICY_PENDING <id>`.
    Pending,
    /// `implemented = false` outside the pending trees.
    Failure,
    /// `implemented = true`.
    Ok,
}

fn normalize(path: &str) -> String {
    path.replace('\\', "/").trim_start_matches("./").to_owned()
}

/// Pure tree check of rule 9: a function of the manifest path (relative to
/// `crates/sentinel-providers/`) and the row's `implemented` value.
#[must_use]
pub fn classify_rule9(manifest_rel_path: &str, implemented: bool) -> Rule9 {
    if implemented {
        return Rule9::Ok;
    }
    let path = normalize(manifest_rel_path);
    if PENDING_TREES.iter().any(|t| path.starts_with(t)) {
        Rule9::Pending
    } else {
        Rule9::Failure
    }
}

/// One failed rule.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Violation {
    /// Provider id (`*` when the file itself does not parse).
    pub id: String,
    /// Rule number of §4.3.4 (1–10).
    pub rule: u8,
    /// Message naming the id and the rule.
    pub message: String,
}

impl Violation {
    fn new(id: &str, rule: u8, detail: impl std::fmt::Display) -> Self {
        Self {
            id: id.to_owned(),
            rule,
            message: format!("policy rule {rule}: provider `{id}`: {detail}"),
        }
    }
}

/// Outcome of a gate run.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct GateReport {
    /// Failed rules.
    pub violations: Vec<Violation>,
    /// Ids to print as `POLICY_PENDING <id>` (rule 9 tolerance).
    pub pending: Vec<String>,
}

/// Runs rules 1–10 of §4.3.4 on `policy_text` against `manifests`.
pub fn run_gate(
    policy_text: &str,
    manifests: &[ManifestFacts],
    fixture_exists: &dyn Fn(&str) -> bool,
) -> GateReport {
    let mut report = GateReport::default();
    let table: toml::Table = match toml::from_str(policy_text) {
        Ok(t) => t,
        Err(e) => {
            report.violations.push(Violation::new(
                "*",
                2,
                format_args!("file does not parse: {e}"),
            ));
            return report;
        }
    };
    let mut rows: Vec<(String, PolicyRow)> = Vec::new();
    for key in table.keys() {
        if key != "providers" {
            report
                .violations
                .push(Violation::new(key, 2, "unknown top-level table"));
        }
    }
    if let Some(providers) = table.get("providers").and_then(toml::Value::as_table) {
        for (id, value) in providers {
            match value.clone().try_into::<PolicyRow>() {
                Ok(row) => rows.push((id.clone(), row)),
                Err(e) => report.violations.push(Violation::new(
                    id,
                    2,
                    format_args!("missing mandatory or unknown field: {e}"),
                )),
            }
        }
    }

    // Rule 1: every manifest id has a row.
    for m in manifests {
        if !table
            .get("providers")
            .and_then(toml::Value::as_table)
            .is_some_and(|p| p.contains_key(&m.id))
        {
            report.violations.push(Violation::new(
                &m.id,
                1,
                format_args!("manifest `{}` has no [providers.{}] row", m.rel_path, m.id),
            ));
        }
    }

    for (id, row) in &rows {
        let manifest = manifests.iter().find(|m| &m.id == id);
        check_row(id, row, manifest, fixture_exists, &mut report);
    }
    report
}

fn check_row(
    id: &str,
    row: &PolicyRow,
    manifest: Option<&ManifestFacts>,
    fixture_exists: &dyn Fn(&str) -> bool,
    report: &mut GateReport,
) {
    let v = &mut report.violations;
    // Rule 2 (conditional mandatory field).
    if row.export_class == ExportClass::AttributionRequired
        && row.attribution.as_deref().is_none_or(str::is_empty)
    {
        v.push(Violation::new(
            id,
            2,
            "`attribution` is mandatory when export_class = attribution_required",
        ));
    }
    // Rule 3: manifest redistribution flag agrees with the export class.
    if let Some(m) = manifest {
        let personal = matches!(
            row.export_class,
            ExportClass::PersonalUse | ExportClass::Forbidden
        );
        if m.commercial_redistribution_allowed && personal {
            v.push(Violation::new(
                id,
                3,
                format_args!(
                    "`{}` sets commercial_redistribution_allowed = true but export_class is {:?}",
                    m.rel_path, row.export_class
                ),
            ));
        }
        if !m.commercial_redistribution_allowed && row.export_class == ExportClass::Allowed {
            v.push(Violation::new(
                id,
                3,
                format_args!(
                    "`{}` sets commercial_redistribution_allowed = false but export_class is allowed",
                    m.rel_path
                ),
            ));
        }
        // Personal-use class invariants (owner decision 2026-12-09):
        // manifest `use_class = "personal_use"` must match `tos_class = "personal_use"`,
        // require opt-in (`fetch_mode = "opt_in_download"`), and stay off by default.
        let is_personal =
            m.use_class == UseClass::PersonalUse || row.tos_class == TosClass::PersonalUse;
        if is_personal {
            if m.use_class != UseClass::PersonalUse || row.tos_class != TosClass::PersonalUse {
                v.push(Violation::new(
                    id,
                    3,
                    format_args!(
                        "`{}` use_class ({:?}) and providers.toml tos_class ({:?}) must both be personal_use",
                        m.rel_path, m.use_class, row.tos_class
                    ),
                ));
            }
            if row.fetch_mode != FetchMode::OptInDownload {
                v.push(Violation::new(
                    id,
                    4,
                    format_args!(
                        "personal_use provider must use fetch_mode = opt_in_download, got {:?}",
                        row.fetch_mode
                    ),
                ));
            }
        }
    }
    // Rule 4: only automatic sources may be enabled by default.
    if row.fetch_mode != FetchMode::Automatic && row.default_enabled {
        v.push(Violation::new(
            id,
            4,
            format_args!(
                "default_enabled = true with fetch_mode {:?}",
                row.fetch_mode
            ),
        ));
    }
    // Rule 5: an open / personal-AI exposure cannot itself be unverified.
    if matches!(
        row.ai_exposure,
        AiExposure::Open | AiExposure::PersonalAiPermitted
    ) && row.unverified.iter().any(|f| f == "ai_exposure")
    {
        v.push(Violation::new(
            id,
            5,
            format_args!(
                "ai_exposure = {:?} is listed as unverified",
                row.ai_exposure
            ),
        ));
    }
    // Rule 6: verified_at is required unless something is unverified.
    if row.verified_at.is_none() && row.unverified.is_empty() {
        v.push(Violation::new(
            id,
            6,
            "verified_at is absent while unverified is empty",
        ));
    }
    if row.implemented {
        // Rule 7: exactly one of canary / canary_gap and of fixtures / fixtures_gap.
        if row.canary.is_some() == row.canary_gap.is_some() {
            v.push(Violation::new(
                id,
                7,
                "exactly one of canary / canary_gap is required",
            ));
        }
        if row.fixtures.is_some() == row.fixtures_gap.is_some() {
            v.push(Violation::new(
                id,
                7,
                "exactly one of fixtures / fixtures_gap is required",
            ));
        }
        // Rule 10: no provider is unlisted.
        if row.limits.is_empty() && manifest.is_none_or(|m| !m.has_rate_limit) {
            v.push(Violation::new(
                id,
                10,
                "no limits rows and no [rate_limit] in the manifest",
            ));
        }
    }
    // Rule 8: the fixtures directory exists.
    if let Some(dir) = &row.fixtures {
        if !fixture_exists(dir) {
            v.push(Violation::new(
                id,
                8,
                format_args!("fixtures directory `tests/fixtures/{dir}` does not exist"),
            ));
        }
    }
    // Rule 9: implemented rows have a manifest; unimplemented manifests are pending
    // only inside the pending trees.
    match manifest {
        None if row.implemented => v.push(Violation::new(
            id,
            9,
            "implemented = true but no provider.toml declares this id",
        )),
        None => {}
        Some(m) => match classify_rule9(&m.rel_path, row.implemented) {
            Rule9::Ok => {}
            Rule9::Pending => report.pending.push(m.id.clone()),
            Rule9::Failure => v.push(Violation::new(
                &m.id,
                9,
                format_args!(
                    "`{}` exists but the row says implemented = false outside the pending trees",
                    m.rel_path
                ),
            )),
        },
    }
}
