//! "Import from PersonalBB": copies the owner's earlier app's API keys from Windows Credential
//! Manager into the Sentinel vault (KEYS panel).
//!
//! PersonalBB stores a key under the generic credential target `PersonalBB/<NAME>` (for example
//! `PersonalBB/BRAPI_TOKEN`); its dev/test runs use the separate prefix `PersonalBB-Dev/`.
//! Sentinel mirrors that isolation: only the `Prod` storage profile reads `PersonalBB/`; every
//! other profile (and an unknown one) reads `PersonalBB-Dev/` only, so a dev build can never touch
//! the real keys.
//!
//! Rule S5: a value goes Credential Manager → this module → `Zeroizing` → the host's
//! `vault.put_secret` frame. It is never logged, returned, serialised or put in an error; the
//! WebView sees only names, labels and counts. Nothing is ever written to or deleted from
//! Credential Manager. Reading is Windows-only; elsewhere the scan reports `supported: false`
//! and the panel hides the button.

use std::collections::HashSet;
use std::future::Future;
use std::sync::Arc;

use serde::{Deserialize, Serialize};
use specta::Type;
use tauri::State;
use zeroize::Zeroizing;

use sentinel_storage::StorageProfile;

use crate::commands::byok::byok_metadata;
use crate::ipc_error::IpcError;
use crate::state::AppState;

/// Credential target prefix of PersonalBB's real keys.
pub const PROD_PREFIX: &str = "PersonalBB/";
/// Credential target prefix of PersonalBB's isolated (dev/test) runs: test keys only.
pub const DEV_PREFIX: &str = "PersonalBB-Dev/";

/// One PersonalBB credential name and the Sentinel KEYS row it fills.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Mapping {
    pub pbb_name: &'static str,
    pub provider_id: &'static str,
    pub key_name: &'static str,
    pub label: &'static str,
}

/// Closed list: one entry per KEYS row. PersonalBB names are those of its `SECRET_NAMES`
/// (`sidecar/src/personalbb_worker/config.py`). Rows with no PersonalBB counterpart are absent.
pub const MAPPINGS: [Mapping; 4] = [
    Mapping {
        pbb_name: "BRAPI_TOKEN",
        provider_id: "brapi",
        key_name: "api_key",
        label: "Brazil equities (brapi)",
    },
    Mapping {
        pbb_name: "TIINGO_API_KEY",
        provider_id: "tiingo",
        key_name: "api_key",
        label: "US equities (Tiingo)",
    },
    Mapping {
        pbb_name: "FRED_API_KEY",
        provider_id: "fred_alfred",
        key_name: "api_key",
        label: "US macro (FRED)",
    },
    Mapping {
        pbb_name: "SEC_USER_AGENT",
        provider_id: "sec_edgar",
        key_name: "user_agent",
        label: "US filings (SEC) · contact",
    },
];

/// The credential target prefix a profile may read. `None` (profile not resolved yet) is
/// treated as dev: the safe side.
#[must_use]
pub fn target_prefix(profile: Option<StorageProfile>) -> &'static str {
    match profile {
        Some(StorageProfile::Prod) => PROD_PREFIX,
        Some(StorageProfile::Dev | StorageProfile::Test) | None => DEV_PREFIX,
    }
}

/// Read-only view of the OS credential store (generic credentials by exact target).
pub trait CredentialSource: Send + Sync {
    /// Whether this OS can be read at all (Windows only).
    fn supported(&self) -> bool;
    /// The raw bytes stored under exactly `target`, or `None` when absent or unreadable.
    fn read(&self, target: &str) -> Option<Zeroizing<Vec<u8>>>;
    /// Whether a non-blank credential exists under `target`. The keyring API has no
    /// existence-only call, so the default reads the value and drops it (zeroized) at once.
    fn exists(&self, target: &str) -> bool {
        self.read(target)
            .is_some_and(|bytes| text_of(&bytes).is_some())
    }
}

/// Windows Credential Manager through the `keyring` crate; unsupported elsewhere.
#[derive(Debug, Default, Clone, Copy)]
pub struct SystemCredentialSource;

#[cfg(windows)]
impl CredentialSource for SystemCredentialSource {
    fn supported(&self) -> bool {
        true
    }

    fn read(&self, target: &str) -> Option<Zeroizing<Vec<u8>>> {
        // `new_with_target` makes `target` the credential's TargetName verbatim. The service
        // and user only fill the unused fields; the lookup is by target.
        let entry = keyring::Entry::new_with_target(target, "PersonalBB", "PersonalBB").ok()?;
        entry.get_secret().ok().map(Zeroizing::new)
    }
}

#[cfg(not(windows))]
impl CredentialSource for SystemCredentialSource {
    fn supported(&self) -> bool {
        false
    }

    fn read(&self, _target: &str) -> Option<Zeroizing<Vec<u8>>> {
        None
    }
}

/// The text of a stored credential: UTF-8 (PersonalBB's encoding), trimmed, non-empty.
fn text_of(bytes: &[u8]) -> Option<Zeroizing<String>> {
    let text = Zeroizing::new(std::str::from_utf8(bytes).ok()?.trim().to_owned());
    (!text.is_empty()).then_some(text)
}

/// One PersonalBB credential that exists, by name only.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct PersonalBbEntryDto {
    /// PersonalBB's name, e.g. `BRAPI_TOKEN`.
    pub name: String,
    /// The KEYS row's label it would fill.
    pub label: String,
    /// The vault provider id of that row (e.g. `brapi`); names only, never a value.
    pub provider_id: String,
    /// The vault key name of that row (e.g. `api_key`).
    pub key_name: String,
}

/// Result of the scan: names only, never values.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct PersonalBbScanDto {
    /// `false` off Windows: the panel hides the button.
    pub supported: bool,
    pub entries: Vec<PersonalBbEntryDto>,
}

/// One credential that was not imported, and why (a short phrase, never a value).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct PersonalBbFailureDto {
    pub name: String,
    pub reason: String,
}

/// Result of the import.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct PersonalBbImportDto {
    pub imported: u32,
    pub failed: Vec<PersonalBbFailureDto>,
}

/// Lists which PersonalBB credentials exist under `prefix`.
#[must_use]
pub fn scan<S: CredentialSource + ?Sized>(source: &S, prefix: &str) -> PersonalBbScanDto {
    if !source.supported() {
        return PersonalBbScanDto {
            supported: false,
            entries: Vec::new(),
        };
    }
    let entries = MAPPINGS
        .iter()
        .filter(|m| source.exists(&format!("{prefix}{}", m.pbb_name)))
        .map(|m| PersonalBbEntryDto {
            name: m.pbb_name.to_owned(),
            label: m.label.to_owned(),
            provider_id: m.provider_id.to_owned(),
            key_name: m.key_name.to_owned(),
        })
        .collect();
    PersonalBbScanDto {
        supported: true,
        entries,
    }
}

/// [`scan`] behind the vault gate, off the async runtime (rule S2).
///
/// A locked vault (or no host) answers `VaultLocked` and never touches the credential store:
/// the scan reads every mapped secret to test that it exists.
///
/// # Errors
///
/// `VaultLocked`, or `Internal` when the blocking task fails.
pub async fn scan_gated(
    vault_unlocked: bool,
    source: Arc<dyn CredentialSource>,
    prefix: &'static str,
) -> Result<PersonalBbScanDto, IpcError> {
    if !vault_unlocked {
        return Err(IpcError::VaultLocked);
    }
    tokio::task::spawn_blocking(move || scan(source.as_ref(), prefix))
        .await
        .map_err(|_| IpcError::internal("personalbb_scan_task"))
}

/// Writes the ticked credentials through `put` (the normal vault write path).
///
/// A row whose Sentinel key is already set (`existing`, as provider id + key name) is skipped
/// and reported as "already set" unless its name is in `overwrite`: an import never replaces
/// a saved key unless the owner explicitly ticked the replacement. A rejected value (for
/// example an invalid SEC contact) is reported per name and does not stop the others; a
/// locked vault or an unavailable host aborts the whole import.
///
/// # Errors
///
/// `InvalidArgument` for a name outside [`MAPPINGS`]; `VaultLocked` and host-code errors from
/// `put`.
pub async fn import_selected<S, F, Fut>(
    source: Arc<S>,
    prefix: &str,
    selected: &[String],
    overwrite: &[String],
    existing: &HashSet<(String, String)>,
    put: F,
) -> Result<PersonalBbImportDto, IpcError>
where
    S: CredentialSource + ?Sized + 'static,
    F: Fn(&'static str, &'static str, Zeroizing<String>) -> Fut,
    Fut: Future<Output = Result<(), IpcError>>,
{
    if !source.supported() {
        return Err(IpcError::invalid_argument("source", "unsupported platform"));
    }
    let mut chosen: Vec<&Mapping> = Vec::new();
    for name in selected {
        let mapping = MAPPINGS
            .iter()
            .find(|m| m.pbb_name == name)
            .ok_or_else(|| IpcError::invalid_argument("names", "unknown credential"))?;
        if !chosen.contains(&mapping) {
            chosen.push(mapping);
        }
    }
    let mut out = PersonalBbImportDto {
        imported: 0,
        failed: Vec::new(),
    };
    for mapping in chosen {
        let fail = |reason: &str| PersonalBbFailureDto {
            name: mapping.pbb_name.to_owned(),
            reason: reason.to_owned(),
        };
        let already_set =
            existing.contains(&(mapping.provider_id.to_owned(), mapping.key_name.to_owned()));
        if already_set && !overwrite.iter().any(|n| n == mapping.pbb_name) {
            out.failed.push(fail("already set"));
            continue;
        }
        // Credential Manager reads are blocking OS calls (rule S2): off the async runtime.
        // The value stays in `Zeroizing` and is never logged.
        let target = format!("{prefix}{}", mapping.pbb_name);
        let reader = Arc::clone(&source);
        let value = tokio::task::spawn_blocking(move || {
            reader.read(&target).and_then(|bytes| text_of(&bytes))
        })
        .await
        .map_err(|_| IpcError::internal("personalbb_import_task"))?;
        let Some(value) = value else {
            out.failed.push(fail("not found"));
            continue;
        };
        match put(mapping.provider_id, mapping.key_name, value).await {
            Ok(()) => out.imported += 1,
            Err(IpcError::CredentialRejected { reason }) => out.failed.push(fail(&reason)),
            Err(error @ (IpcError::VaultLocked | IpcError::Host { .. })) => return Err(error),
            Err(_) => out.failed.push(fail("refused")),
        }
    }
    tracing::info!(
        target: "sentinel::ipc",
        imported = out.imported,
        failed = out.failed.len(),
        "personalbb import finished"
    );
    Ok(out)
}

/// Which PersonalBB credentials exist (names only). Off Windows: `supported: false`.
#[tauri::command]
#[specta::specta]
///
/// # Errors
///
/// `VaultLocked` when the vault is locked or no host runs: nothing is read from the
/// credential store then.
pub async fn personalbb_scan(state: State<'_, AppState>) -> Result<PersonalBbScanDto, IpcError> {
    scan_gated(
        state.host.status().vault_unlocked,
        Arc::clone(&state.personalbb),
        target_prefix(state.profile.get().copied()),
    )
    .await
}

/// Imports the named PersonalBB credentials into the unlocked vault. A row whose Sentinel key
/// is already set is skipped unless its name is also in `overwrite`.
///
/// # Errors
///
/// `VaultLocked` when the vault is locked, `InvalidArgument` for an unknown name or an
/// unsupported platform, host-code errors.
#[tauri::command]
#[specta::specta]
pub async fn personalbb_import(
    state: State<'_, AppState>,
    names: Vec<String>,
    overwrite: Vec<String>,
) -> Result<PersonalBbImportDto, IpcError> {
    if !state.host.status().vault_unlocked {
        return Err(IpcError::VaultLocked);
    }
    let prefix = target_prefix(state.profile.get().copied());
    let existing: HashSet<(String, String)> = byok_metadata(&state)
        .await?
        .into_iter()
        .map(|m| (m.provider_id, m.key_name))
        .collect();
    let host = state.host.clone();
    import_selected(
        Arc::clone(&state.personalbb),
        prefix,
        &names,
        &overwrite,
        &existing,
        |provider, key, secret| {
            let host = host.clone();
            async move { host.put_secret(provider, key, secret).await }
        },
    )
    .await
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]
    use std::collections::HashMap;
    use std::sync::Mutex;

    use super::*;

    /// In-memory credential store that records every target it was asked for.
    struct Fake {
        supported: bool,
        items: HashMap<String, Vec<u8>>,
        asked: Mutex<Vec<String>>,
    }

    impl Fake {
        fn new(items: &[(&str, &str)]) -> Self {
            Self {
                supported: true,
                items: items
                    .iter()
                    .map(|(k, v)| ((*k).to_owned(), v.as_bytes().to_vec()))
                    .collect(),
                asked: Mutex::new(Vec::new()),
            }
        }
    }

    impl CredentialSource for Fake {
        fn supported(&self) -> bool {
            self.supported
        }
        fn read(&self, target: &str) -> Option<Zeroizing<Vec<u8>>> {
            self.asked.lock().unwrap().push(target.to_owned());
            self.items.get(target).cloned().map(Zeroizing::new)
        }
    }

    const CANARY: &str = "CANARY-PBB-KEY-4242";

    #[test]
    fn mappings_cover_distinct_rows() {
        let mut keys: Vec<_> = MAPPINGS
            .iter()
            .map(|m| (m.provider_id, m.key_name))
            .collect();
        keys.sort_unstable();
        keys.dedup();
        assert_eq!(keys.len(), MAPPINGS.len());
        for m in MAPPINGS {
            assert!(sentinel_core::ProviderId::new(m.provider_id).is_ok());
        }
    }

    #[test]
    fn prefix_isolation_prod_reads_real_everything_else_dev() {
        assert_eq!(target_prefix(Some(StorageProfile::Prod)), "PersonalBB/");
        assert_eq!(target_prefix(Some(StorageProfile::Dev)), "PersonalBB-Dev/");
        assert_eq!(target_prefix(Some(StorageProfile::Test)), "PersonalBB-Dev/");
        assert_eq!(target_prefix(None), "PersonalBB-Dev/");
    }

    #[test]
    fn scan_lists_names_only_and_skips_blank_entries() {
        let fake = Fake::new(&[
            ("PersonalBB/BRAPI_TOKEN", CANARY),
            ("PersonalBB/FRED_API_KEY", "   "),
            ("PersonalBB/POLYGON_API_KEY", CANARY),
        ]);
        let scan = scan(&fake, PROD_PREFIX);
        assert!(scan.supported);
        assert_eq!(
            scan.entries,
            vec![PersonalBbEntryDto {
                name: "BRAPI_TOKEN".into(),
                label: "Brazil equities (brapi)".into(),
                provider_id: "brapi".into(),
                key_name: "api_key".into(),
            }]
        );
        assert!(!serde_json::to_string(&scan).unwrap().contains("CANARY"));
    }

    #[test]
    fn scan_in_a_dev_profile_never_asks_for_a_real_target() {
        let fake = Fake::new(&[
            ("PersonalBB/BRAPI_TOKEN", CANARY),
            ("PersonalBB-Dev/TIINGO_API_KEY", "dev-key"),
        ]);
        let scan = scan(&fake, target_prefix(Some(StorageProfile::Dev)));
        assert_eq!(scan.entries.len(), 1);
        assert_eq!(scan.entries[0].name, "TIINGO_API_KEY");
        assert!(fake
            .asked
            .lock()
            .unwrap()
            .iter()
            .all(|t| t.starts_with("PersonalBB-Dev/")));
    }

    #[test]
    fn unsupported_platform_reports_no_entries() {
        let mut fake = Fake::new(&[("PersonalBB/BRAPI_TOKEN", CANARY)]);
        fake.supported = false;
        let scan = scan(&fake, PROD_PREFIX);
        assert!(!scan.supported);
        assert!(scan.entries.is_empty());
        assert!(fake.asked.lock().unwrap().is_empty());
    }

    type Puts = Mutex<Vec<(String, String, String)>>;

    fn recorder<'a>(
        puts: &'a Puts,
        reject: Option<&'static str>,
    ) -> impl Fn(
        &'static str,
        &'static str,
        Zeroizing<String>,
    ) -> std::future::Ready<Result<(), IpcError>>
           + 'a {
        move |provider, key, secret| {
            if reject == Some(provider) {
                return std::future::ready(Err(IpcError::credential_rejected(
                    "contact email is a placeholder",
                )));
            }
            puts.lock()
                .unwrap()
                .push((provider.to_owned(), key.to_owned(), secret.to_string()));
            std::future::ready(Ok(()))
        }
    }

    #[tokio::test]
    async fn import_writes_only_the_ticked_names_through_the_put_path() {
        let fake = Arc::new(Fake::new(&[
            ("PersonalBB/BRAPI_TOKEN", "brapi-secret\n"),
            ("PersonalBB/TIINGO_API_KEY", "tiingo-secret"),
            ("PersonalBB/FRED_API_KEY", "fred-secret"),
        ]));
        let puts = Puts::default();
        let out = import_selected(
            Arc::clone(&fake),
            PROD_PREFIX,
            &["BRAPI_TOKEN".to_owned(), "FRED_API_KEY".to_owned()],
            &[],
            &HashSet::new(),
            recorder(&puts, None),
        )
        .await
        .unwrap();
        assert_eq!(out.imported, 2);
        assert!(out.failed.is_empty());
        let puts = puts.lock().unwrap();
        assert_eq!(
            *puts,
            vec![
                ("brapi".into(), "api_key".into(), "brapi-secret".into()),
                ("fred_alfred".into(), "api_key".into(), "fred-secret".into()),
            ]
        );
        // The result carries counts and names, never a value.
        assert!(!serde_json::to_string(&out).unwrap().contains("secret"));
    }

    #[tokio::test]
    async fn a_rejected_value_is_reported_and_the_rest_still_import() {
        let fake = Arc::new(Fake::new(&[
            ("PersonalBB/SEC_USER_AGENT", "App someone@example.com"),
            ("PersonalBB/BRAPI_TOKEN", CANARY),
        ]));
        let puts = Puts::default();
        let out = import_selected(
            Arc::clone(&fake),
            PROD_PREFIX,
            &["SEC_USER_AGENT".to_owned(), "BRAPI_TOKEN".to_owned()],
            &[],
            &HashSet::new(),
            recorder(&puts, Some("sec_edgar")),
        )
        .await
        .unwrap();
        assert_eq!(out.imported, 1);
        assert_eq!(
            out.failed,
            vec![PersonalBbFailureDto {
                name: "SEC_USER_AGENT".into(),
                reason: "contact email is a placeholder".into()
            }]
        );
    }

    #[tokio::test]
    async fn a_locked_vault_aborts_and_unknown_names_are_refused() {
        let fake = Arc::new(Fake::new(&[("PersonalBB/BRAPI_TOKEN", CANARY)]));
        let locked = import_selected(
            Arc::clone(&fake),
            PROD_PREFIX,
            &["BRAPI_TOKEN".to_owned()],
            &[],
            &HashSet::new(),
            |_, _, _| std::future::ready(Err(IpcError::VaultLocked)),
        )
        .await;
        assert_eq!(locked.unwrap_err(), IpcError::VaultLocked);
        let puts = Puts::default();
        let unknown = import_selected(
            Arc::clone(&fake),
            PROD_PREFIX,
            &["POLYGON_API_KEY".to_owned()],
            &[],
            &HashSet::new(),
            recorder(&puts, None),
        )
        .await;
        assert!(matches!(unknown, Err(IpcError::InvalidArgument { .. })));
        assert!(puts.lock().unwrap().is_empty());
    }

    #[tokio::test]
    async fn import_in_a_dev_profile_reads_only_dev_targets() {
        let fake = Arc::new(Fake::new(&[("PersonalBB/BRAPI_TOKEN", CANARY)]));
        let puts = Puts::default();
        let out = import_selected(
            Arc::clone(&fake),
            target_prefix(Some(StorageProfile::Test)),
            &["BRAPI_TOKEN".to_owned()],
            &[],
            &HashSet::new(),
            recorder(&puts, None),
        )
        .await
        .unwrap();
        assert_eq!(out.imported, 0);
        assert_eq!(out.failed[0].reason, "not found");
        assert!(puts.lock().unwrap().is_empty());
        assert!(fake
            .asked
            .lock()
            .unwrap()
            .iter()
            .all(|t| t.starts_with("PersonalBB-Dev/")));
    }

    #[tokio::test]
    async fn a_locked_vault_scan_reads_nothing_from_the_credential_store() {
        let fake = Arc::new(Fake::new(&[("PersonalBB/BRAPI_TOKEN", CANARY)]));
        let source: Arc<dyn CredentialSource> = fake.clone();
        let locked = scan_gated(false, source.clone(), PROD_PREFIX).await;
        assert_eq!(locked.unwrap_err(), IpcError::VaultLocked);
        assert!(fake.asked.lock().unwrap().is_empty());
        let unlocked = scan_gated(true, source, PROD_PREFIX).await.unwrap();
        assert_eq!(unlocked.entries.len(), 1);
        assert!(!fake.asked.lock().unwrap().is_empty());
    }

    fn set_rows(rows: &[(&str, &str)]) -> HashSet<(String, String)> {
        rows.iter()
            .map(|(p, k)| ((*p).to_owned(), (*k).to_owned()))
            .collect()
    }

    #[tokio::test]
    async fn an_already_set_row_is_skipped_unless_explicitly_overwritten() {
        let fake = Arc::new(Fake::new(&[
            ("PersonalBB/BRAPI_TOKEN", "new-brapi"),
            ("PersonalBB/FRED_API_KEY", "new-fred"),
            ("PersonalBB/TIINGO_API_KEY", "new-tiingo"),
        ]));
        let existing = set_rows(&[("brapi", "api_key"), ("fred_alfred", "api_key")]);
        let puts = Puts::default();
        let names = [
            "BRAPI_TOKEN".to_owned(),
            "FRED_API_KEY".to_owned(),
            "TIINGO_API_KEY".to_owned(),
        ];
        let out = import_selected(
            Arc::clone(&fake),
            PROD_PREFIX,
            &names,
            &["FRED_API_KEY".to_owned()],
            &existing,
            recorder(&puts, None),
        )
        .await
        .unwrap();
        assert_eq!(out.imported, 2);
        assert_eq!(
            out.failed,
            vec![PersonalBbFailureDto {
                name: "BRAPI_TOKEN".into(),
                reason: "already set".into()
            }]
        );
        let written: Vec<String> = puts.lock().unwrap().iter().map(|p| p.0.clone()).collect();
        assert_eq!(written, vec!["fred_alfred", "tiingo"]);
        // The skipped row's value was never even read.
        assert!(!fake
            .asked
            .lock()
            .unwrap()
            .contains(&"PersonalBB/BRAPI_TOKEN".to_owned()));
    }
}
