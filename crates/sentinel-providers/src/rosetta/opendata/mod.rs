//! OpenData.org bulk-only, fixture-only adapter (SPEC-0025 §4.3.4, Amendment A1.3).
//!
//! OpenData.org distributes its entity graph only as bulk downloads under
//! CDLA-Permissive-2.0 and has no public REST API. This module ships no gateway and
//! no `ProviderManifest`; its licence notice lives in `notice.toml` (A1.3).

use sentinel_core::rosetta::IdentifierKind;
use sentinel_core::OpenDataId;
use serde::Deserialize;

use crate::rosetta::error::RosettaError;

/// Embedded `notice.toml` (NOT a `ProviderManifest`, A1.3).
pub const OPENDATA_NOTICE_TOML: &str = include_str!("notice.toml");

/// Required attribution notice whenever OpenData.org-derived IDs are rendered (§4.3.4).
pub const OPENDATA_NOTICE: &str =
    "Contains data from OpenData.org, made available under CDLA-Permissive-2.0.";

/// Parsed `opendata/notice.toml` licence and distribution metadata.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OpenDataSourceNotice {
    pub id: String,
    pub access: String,
    pub live_api: bool,
    pub licence: String,
    pub commercial_redistribution_allowed: bool,
    pub notice: String,
}

impl OpenDataSourceNotice {
    /// Parses the embedded `opendata/notice.toml`.
    pub fn embedded() -> Result<Self, RosettaError> {
        toml::from_str(OPENDATA_NOTICE_TOML)
            .map_err(|_| RosettaError::InvalidConfig("opendata notice.toml failed to parse"))
    }
}

/// One issuer record supplied by an [`OpenDataSource`] implementation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OpenDataRecord {
    pub id: OpenDataId,
    pub name: String,
    pub jurisdiction: Option<String>,
    pub identifiers: Vec<(IdentifierKind, String)>,
}

/// Frozen contract for local/bulk OpenData.org lookups (§4.3.4).
///
/// Production runs with `None` until the future bulk-import Spec (CS-10) lands.
pub trait OpenDataSource: Send + Sync {
    /// Deterministic lookup by canonical identifier scheme (`Lei`, `SecCik`, `Cnpj`, `Isin`).
    fn by_identifier(&self, scheme: IdentifierKind, value: &str) -> Vec<OpenDataRecord>;

    /// Name lookup (always yields `FuzzyName` -> `Pending`, never deterministic).
    fn by_name(&self, name: &str, jurisdiction: Option<&str>) -> Vec<OpenDataRecord>;
}

/// Synthetic fixture-backed [`OpenDataSource`] for offline tests (§4.3.4, §4.3.6).
#[derive(Debug, Clone)]
pub struct FixtureOpenDataSource {
    records: Vec<OpenDataRecord>,
}

#[derive(Deserialize)]
struct RawFixtureFile {
    #[serde(rename = "_synthetic")]
    _synthetic: String,
    records: Vec<RawFixtureRecord>,
}

#[derive(Deserialize)]
struct RawFixtureRecord {
    id: String,
    name: String,
    jurisdiction: Option<String>,
    identifiers: Vec<(String, String)>,
}

impl FixtureOpenDataSource {
    /// Parses a synthetic OpenData JSON fixture (stripping the mandatory `_synthetic` marker).
    pub fn from_json_str(json: &str) -> Result<Self, RosettaError> {
        let parsed: RawFixtureFile = sonic_rs::from_str(json).map_err(|_| RosettaError::Parse {
            provider: "opendata",
            reason: "invalid synthetic opendata fixture json",
        })?;
        let mut records = Vec::with_capacity(parsed.records.len());
        for rec in parsed.records {
            let id = OpenDataId::parse(&rec.id)?;
            let mut identifiers = Vec::with_capacity(rec.identifiers.len());
            for (kind_s, val) in rec.identifiers {
                if let Some(kind) = IdentifierKind::from_id_type(&kind_s) {
                    identifiers.push((kind, val));
                }
            }
            records.push(OpenDataRecord {
                id,
                name: rec.name,
                jurisdiction: rec.jurisdiction,
                identifiers,
            });
        }
        Ok(Self { records })
    }

    /// Loads the synthetic fixture committed under `src/rosetta/fixtures/opendata/records.json`.
    #[cfg(test)]
    pub fn bundled() -> Result<Self, RosettaError> {
        Self::from_json_str(include_str!("../fixtures/opendata/records.json"))
    }
}

impl OpenDataSource for FixtureOpenDataSource {
    fn by_identifier(&self, scheme: IdentifierKind, value: &str) -> Vec<OpenDataRecord> {
        let needle = value.trim().to_ascii_uppercase();
        self.records
            .iter()
            .filter(|r| {
                r.identifiers
                    .iter()
                    .any(|(k, v)| *k == scheme && v.eq_ignore_ascii_case(&needle))
            })
            .cloned()
            .collect()
    }

    fn by_name(&self, name: &str, jurisdiction: Option<&str>) -> Vec<OpenDataRecord> {
        let needle = name.trim().to_ascii_lowercase();
        if needle.is_empty() {
            return Vec::new();
        }
        self.records
            .iter()
            .filter(|r| {
                let jur_ok = jurisdiction.is_none_or(|j| {
                    r.jurisdiction
                        .as_deref()
                        .is_some_and(|rj| rj.eq_ignore_ascii_case(j))
                });
                jur_ok && r.name.to_ascii_lowercase().contains(&needle)
            })
            .cloned()
            .collect()
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]
    use super::*;
    use sentinel_core::ProviderManifest;

    #[test]
    fn notice_toml_parses_and_is_not_a_provider_manifest() {
        let notice = OpenDataSourceNotice::embedded().unwrap();
        assert_eq!(notice.id, "opendata");
        assert!(!notice.live_api);
        assert_eq!(notice.licence, "CDLA-Permissive-2.0");
        assert!(!notice.notice.is_empty());
        assert_eq!(notice.notice, OPENDATA_NOTICE);
        assert!(ProviderManifest::from_toml_str(OPENDATA_NOTICE_TOML).is_err());
        // Confirm no provider.toml exists under src/rosetta/opendata/ (A1.3)
        let forbidden = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("src/rosetta/opendata/provider.toml");
        assert!(!forbidden.exists());
    }

    #[test]
    fn fixture_source_resolves_identifier_and_name() {
        let src = FixtureOpenDataSource::bundled().unwrap();
        let hits = src.by_identifier(IdentifierKind::Lei, "HWUPKR0MPOU8FGXBT394");
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].id.as_str(), "synthetic-od-0002");

        let fuzzy = src.by_name("Cedarwood", Some("BR"));
        assert_eq!(fuzzy.len(), 1);
        assert_eq!(fuzzy[0].id.as_str(), "synthetic-od-0003");
    }
}
