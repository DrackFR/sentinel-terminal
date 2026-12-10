//! SPEC-0028 §4.8 fixture gates as pure functions of a fixtures root (Amendment A3
//! item 3): family discovery and the provenance inventory walk. The real tests call
//! them on `tests/fixtures/`; the carve-out tests call them on a tempdir tree.
#![allow(dead_code, clippy::unwrap_used, clippy::expect_used)]

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use serde::Deserialize;

/// Top-level folders family discovery skips: news (SPEC-0032, Amendment A1), rates
/// (SPEC-0030) and econ_calendar (SPEC-0031) are not PersonalBB families (A3).
pub const DISCOVERY_SKIP: [&str; 3] = ["news", "rates", "econ_calendar"];
/// Top-level folders the provenance inventory skips: only news, which SPEC-0032's own
/// `FIXTURES.toml` covers (Amendment A1). Rates and econ_calendar still need rows (A3).
pub const INVENTORY_SKIP: [&str; 1] = ["news"];
/// The inventory files themselves are not fixtures.
pub const INVENTORY_FILES: [&str; 2] = ["FIXTURES.toml", "FAMILIES.toml"];

/// `crates/sentinel-providers/tests/fixtures`.
pub fn fixtures_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures")
}

fn walk(dir: &Path, root: &Path, out: &mut Vec<String>) {
    let mut entries: Vec<PathBuf> = std::fs::read_dir(dir)
        .unwrap()
        .map(|e| e.unwrap().path())
        .collect();
    entries.sort();
    for path in entries {
        if path.is_dir() {
            walk(&path, root, out);
        } else {
            let rel = path.strip_prefix(root).unwrap();
            let rel: Vec<String> = rel
                .components()
                .map(|c| c.as_os_str().to_string_lossy().into_owned())
                .collect();
            out.push(rel.join("/"));
        }
    }
}

/// Every file under `root`, as sorted `/`-separated paths relative to `root`.
pub fn list_files(root: &Path) -> Vec<String> {
    let mut out = Vec::new();
    walk(root, root, &mut out);
    out
}

fn top_folder(rel: &str) -> Option<&str> {
    rel.split_once('/').map(|(top, _)| top)
}

/// Family discovery: every directory under `root` that directly holds a file, minus
/// the carved-out top-level folders. Flat files in `root` belong to no family.
pub fn discover_families(root: &Path) -> BTreeSet<String> {
    list_files(root)
        .into_iter()
        .filter(|f| !top_folder(f).is_some_and(|t| DISCOVERY_SKIP.contains(&t)))
        .filter_map(|f| f.rsplit_once('/').map(|(dir, _)| dir.to_owned()))
        .collect()
}

/// One `[[fixture]]` row of `FIXTURES.toml`.
#[derive(Debug, Clone, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct FixtureRow {
    /// Path relative to the fixtures root.
    pub path: String,
    /// Policy row id of the provider.
    pub provider: String,
    /// `synthetic` or `official_public`.
    pub origin: String,
    /// HTTP status the fixture stands for.
    pub status: u16,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Inventory {
    #[serde(default)]
    fixture: Vec<FixtureRow>,
}

/// Parses `FIXTURES.toml`.
pub fn parse_inventory(text: &str) -> Result<Vec<FixtureRow>, String> {
    toml::from_str::<Inventory>(text)
        .map(|i| i.fixture)
        .map_err(|e| e.to_string())
}

/// The inventory check of §4.8.3 on `root`: every file outside `INVENTORY_SKIP` has
/// exactly one row, every row names an existing file, and origins are in the closed
/// set. Returns one message per problem; empty means the check passes.
pub fn inventory_violations(root: &Path, rows: &[FixtureRow]) -> Vec<String> {
    let mut problems = Vec::new();
    let mut count: BTreeMap<&str, usize> = BTreeMap::new();
    for row in rows {
        *count.entry(row.path.as_str()).or_default() += 1;
        if !matches!(row.origin.as_str(), "synthetic" | "official_public") {
            problems.push(format!("{}: unknown origin `{}`", row.path, row.origin));
        }
    }
    let files: Vec<String> = list_files(root)
        .into_iter()
        .filter(|f| !INVENTORY_FILES.contains(&f.as_str()))
        .filter(|f| !top_folder(f).is_some_and(|t| INVENTORY_SKIP.contains(&t)))
        .collect();
    for f in &files {
        match count.get(f.as_str()).copied().unwrap_or(0) {
            1 => {}
            0 => problems.push(format!("{f}: no FIXTURES.toml row")),
            n => problems.push(format!("{f}: {n} FIXTURES.toml rows")),
        }
    }
    for path in count.keys() {
        if !files.iter().any(|f| f == path) {
            problems.push(format!("{path}: row names no fixture file"));
        }
    }
    problems
}

/// The licence part of §4.8.3: `byok_vendor` / `prohibited_automated` providers have
/// only synthetic fixtures, and `official_public` is used only where the export class
/// is `allowed` or `attribution_required`.
pub fn origin_violations(rows: &[FixtureRow]) -> Vec<String> {
    use sentinel_providers::policy::{policy, ExportClass, TosClass};
    let pf = policy().unwrap();
    let mut problems = Vec::new();
    for row in rows {
        let Some(p) = pf.row(&row.provider) else {
            problems.push(format!("{}: unknown provider `{}`", row.path, row.provider));
            continue;
        };
        if matches!(
            p.tos_class,
            TosClass::ByokVendor | TosClass::ProhibitedAutomated
        ) && row.origin != "synthetic"
        {
            problems.push(format!(
                "{}: provider `{}` is {:?}, so its fixtures must be synthetic",
                row.path, row.provider, p.tos_class
            ));
        }
        if row.origin == "official_public"
            && !matches!(
                p.export_class,
                ExportClass::Allowed | ExportClass::AttributionRequired
            )
        {
            problems.push(format!(
                "{}: official_public fixture for export class {:?}",
                row.path, p.export_class
            ));
        }
    }
    problems
}

/// A throwaway directory tree under the OS temp dir, removed on drop.
pub struct TempTree(pub PathBuf);

impl TempTree {
    /// Creates `<temp>/sentinel-fixtures-<tag>-<pid>` holding `files` (empty bodies).
    pub fn new(tag: &str, files: &[&str]) -> Self {
        let root = std::env::temp_dir().join(format!(
            "sentinel-fixtures-{tag}-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&root);
        for f in files {
            let path = root.join(f);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(&path, b"{}").unwrap();
        }
        Self(root)
    }
}

impl Drop for TempTree {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}
