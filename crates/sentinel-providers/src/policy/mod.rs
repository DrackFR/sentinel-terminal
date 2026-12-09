//! Provider policy manifest (SPEC-0028 §4.3): the single canonical terms-and-limits
//! file `providers.toml`, embedded with `include_str!` and parsed once.
//!
//! * [`PolicyRow`]: ToS class, export class, licence, AI exposure, verification, fetch
//!   mode, delay, revision behaviour, canary/fixtures pointers and per-credential
//!   limit rows of one provider id.
//! * [`gate`]: the pure checks of the `policy_gate` test (§4.3.4).
//! * [`limits`]: per-credential limit selection (§4.2.7).
//! * [`FetchGate`] / [`OptInGrant`]: the opt-in gate (§4.3.5).
//!
//! SPEC-0014's `provider_terms.toml` derives from this file (X-14); the types move to
//! `sentinel-core` later (X-02).

pub mod gate;
pub mod limits;

use std::collections::{BTreeMap, HashMap};
use std::sync::{Arc, OnceLock, PoisonError, RwLock};

use sentinel_core::ProviderId;
use serde::Deserialize;

use crate::error::ProviderError;

/// The embedded canonical policy file.
pub const PROVIDERS_TOML: &str = include_str!("providers.toml");

/// Terms-of-service class.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TosClass {
    /// Open-data licence (ODbL, CC-BY, ...).
    OpenData,
    /// Public domain (e.g. US Government works).
    PublicDomain,
    /// Free API under the vendor's terms.
    FreeApiTerms,
    /// Paid / BYOK vendor.
    ByokVendor,
    /// The source forbids automated collection.
    ProhibitedAutomated,
    /// The data contains personal data (LGPD / GDPR).
    PersonalData,
    /// Unofficial / personal-use-only source (owner decision 2026-12-09; audit P-65).
    /// Off by default, clearly labelled, never enabled in distributed builds.
    PersonalUse,
}

/// What the user may do with exported data.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ExportClass {
    /// Free redistribution.
    Allowed,
    /// Redistribution with attribution.
    AttributionRequired,
    /// Personal, non-commercial use only.
    PersonalUse,
    /// No export at all.
    Forbidden,
}

/// Whether the data may be sent to an AI tool (SPEC-0014 mapping, §4.3.3).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AiExposure {
    /// Open data: may be served.
    Open,
    /// The terms permit personal AI use.
    PersonalAiPermitted,
    /// Personal use, AI use not verified: withheld until acknowledged.
    PersonalUnverified,
    /// Never served to an AI tool.
    Never,
}

/// How data may be fetched (§4.3.5).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FetchMode {
    /// Network fetches proceed.
    Automatic,
    /// Network fetches need a host-supplied user grant.
    OptInDownload,
    /// Never fetched over the network; only user-supplied bytes are parsed.
    ManualImport,
    /// The provider may not be registered.
    Prohibited,
}

/// Publication delay kind.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DelayKind {
    /// Real time.
    Realtime,
    /// Delayed by `minutes`.
    Delayed,
    /// End of day.
    Eod,
    /// On a release calendar.
    Release,
}

/// Basis of `known_at`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DelayBasis {
    /// The source publishes the instant.
    Official,
    /// First capture by Sentinel.
    Fetch,
}

/// Publication delay of a provider.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Delay {
    /// Delay kind.
    pub kind: DelayKind,
    /// Delay in minutes (0 when not applicable).
    #[serde(default)]
    pub minutes: u32,
    /// Basis of `known_at`.
    pub basis: DelayBasis,
}

/// Revision behaviour of a provider.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Revision {
    /// Values are never revised.
    None,
    /// The source exposes vintages.
    VintageApi,
    /// Values change without notice.
    SilentRevisions,
    /// Preliminary values become final.
    PreliminaryThenFinal,
}

/// Credential state a limit row applies to (§4.2.7).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CredentialKind {
    /// Keyless.
    None,
    /// Free key.
    Key,
    /// Paid plan.
    Paid,
}

/// Unit of a limit window (§4.2.6).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LimitUnitName {
    /// One per HTTP request.
    Request,
    /// Venue weight (Hyperliquid).
    Weight,
    /// Distinct symbols (Tiingo).
    Symbol,
    /// Mapping jobs (OpenFIGI).
    Job,
}

/// One `[[providers.<id>.limits]]` row.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LimitRow {
    /// Credential state this row applies to.
    pub credential: CredentialKind,
    /// Units allowed per window.
    pub max: u32,
    /// Window length in seconds.
    pub per_s: u32,
    /// Units allowed back to back (default 1).
    #[serde(default = "one")]
    pub burst: u32,
    /// What one unit counts.
    pub unit: LimitUnitName,
}

const fn one() -> u32 {
    1
}

/// One `[providers.<id>]` row (§4.3.2).
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PolicyRow {
    /// Terms-of-service class.
    pub tos_class: TosClass,
    /// Export class.
    pub export_class: ExportClass,
    /// SPDX id or `LicenseRef-`.
    pub licence: String,
    /// Attribution text (required when `export_class = attribution_required`).
    #[serde(default)]
    pub attribution: Option<String>,
    /// Whether derived databases must keep the licence.
    #[serde(default)]
    pub share_alike: bool,
    /// AI exposure.
    pub ai_exposure: AiExposure,
    /// Optional user-facing notice.
    #[serde(default)]
    pub notice: Option<String>,
    /// Terms page.
    pub terms_url: String,
    /// Date the implementer read `terms_url`.
    #[serde(default)]
    pub verified_at: Option<toml::value::Datetime>,
    /// Fields not confirmed against `terms_url`.
    #[serde(default)]
    pub unverified: Vec<String>,
    /// Fetch mode.
    pub fetch_mode: FetchMode,
    /// Whether the provider is enabled without user action.
    #[serde(default)]
    pub default_enabled: bool,
    /// Publication delay.
    #[serde(default)]
    pub delay: Option<Delay>,
    /// Revision behaviour.
    #[serde(default)]
    pub revision: Option<Revision>,
    /// Canary check id.
    #[serde(default)]
    pub canary: Option<String>,
    /// Why there is no canary.
    #[serde(default)]
    pub canary_gap: Option<String>,
    /// Fixture family directory under `tests/fixtures/`.
    #[serde(default)]
    pub fixtures: Option<String>,
    /// Why there are no fixtures.
    #[serde(default)]
    pub fixtures_gap: Option<String>,
    /// `false` = terms-only row for a known-but-unimplemented source.
    #[serde(default = "yes")]
    pub implemented: bool,
    /// Per-credential limit rows.
    #[serde(default)]
    pub limits: Vec<LimitRow>,
}

const fn yes() -> bool {
    true
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct PolicyDoc {
    providers: BTreeMap<String, PolicyRow>,
}

/// The parsed policy file, keyed by provider id.
#[derive(Debug, Clone, PartialEq)]
pub struct PolicyFile {
    rows: BTreeMap<String, PolicyRow>,
}

impl PolicyFile {
    /// Strict parse: any unknown field, missing mandatory field or bad value fails.
    pub fn parse(text: &str) -> Result<Self, ProviderError> {
        let doc: PolicyDoc = toml::from_str(text)
            .map_err(|e| ProviderError::Policy(format!("providers.toml: {e}")))?;
        Ok(Self {
            rows: doc.providers,
        })
    }

    /// The row of a provider id.
    #[must_use]
    pub fn row(&self, id: &str) -> Option<&PolicyRow> {
        self.rows.get(id)
    }

    /// Every `(id, row)`, ordered by id.
    pub fn rows(&self) -> impl Iterator<Item = (&str, &PolicyRow)> {
        self.rows.iter().map(|(k, v)| (k.as_str(), v))
    }

    /// Number of rows.
    #[must_use]
    pub fn len(&self) -> usize {
        self.rows.len()
    }

    /// Whether the file has no row.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.rows.is_empty()
    }
}

/// The embedded policy file, parsed once.
pub fn policy() -> Result<&'static PolicyFile, ProviderError> {
    static PARSED: OnceLock<Result<PolicyFile, ProviderError>> = OnceLock::new();
    PARSED
        .get_or_init(|| PolicyFile::parse(PROVIDERS_TOML))
        .as_ref()
        .map_err(Clone::clone)
}

/// A user's opt-in for an opt-in-download provider. Constructed only by the host after
/// explicit user confirmation (X-26); held in memory only.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OptInGrant {
    /// Provider the grant is for.
    pub provider: ProviderId,
    /// When the user granted it.
    pub granted_at: jiff::Timestamp,
}

/// In-memory grants, shared by a registry and the gateways it builds.
pub type GrantTable = Arc<RwLock<HashMap<ProviderId, OptInGrant>>>;

/// The opt-in check run before any transport call (§4.3.5).
#[derive(Debug, Clone)]
pub struct FetchGate {
    provider: ProviderId,
    mode: FetchMode,
    grants: GrantTable,
}

impl FetchGate {
    /// Gate for `provider` with `mode`, reading `grants`.
    #[must_use]
    pub fn new(provider: ProviderId, mode: FetchMode, grants: GrantTable) -> Self {
        Self {
            provider,
            mode,
            grants,
        }
    }

    /// The gated provider's fetch mode.
    #[must_use]
    pub fn mode(&self) -> FetchMode {
        self.mode
    }

    /// `Ok` when a network fetch may proceed.
    pub fn check(&self) -> Result<(), ProviderError> {
        match self.mode {
            FetchMode::Automatic => Ok(()),
            FetchMode::OptInDownload => {
                let granted = self
                    .grants
                    .read()
                    .unwrap_or_else(PoisonError::into_inner)
                    .contains_key(&self.provider);
                if granted {
                    Ok(())
                } else {
                    Err(self.refusal())
                }
            }
            FetchMode::ManualImport => Err(self.refusal()),
            FetchMode::Prohibited => Err(ProviderError::Policy(format!(
                "provider `{}` is prohibited",
                self.provider
            ))),
        }
    }

    fn refusal(&self) -> ProviderError {
        ProviderError::OptInRequired {
            provider: self.provider.clone(),
            fetch_mode: self.mode,
        }
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]
    use super::*;

    #[test]
    fn embedded_file_parses_and_fits_the_budget() {
        let p = policy().unwrap();
        assert_eq!(p.len(), 34, "{}", p.len());
        assert!(
            PROVIDERS_TOML.len() <= 64 * 1024,
            "§5: embedded file <= 64 KiB"
        );
    }

    #[test]
    fn unknown_field_is_rejected() {
        let bad = "[providers.x]\nbogus = 1\n";
        assert!(PolicyFile::parse(bad).is_err());
    }
}
