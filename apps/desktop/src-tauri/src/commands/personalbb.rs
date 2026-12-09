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

use std::future::Future;

use serde::{Deserialize, Serialize};
use specta::Type;
use tauri::State;
use zeroize::Zeroizing;

use sentinel_storage::StorageProfile;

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
        .filter(|m| {
            source
                .read(&format!("{prefix}{}", m.pbb_name))
                .is_some_and(|bytes| text_of(&bytes).is_some())
        })
        .map(|m| PersonalBbEntryDto {
            name: m.pbb_name.to_owned(),
            label: m.label.to_owned(),
        })
        .collect();
    PersonalBbScanDto {
        supported: true,
        entries,
    }
}

/// Writes the ticked credentials through `put` (the normal vault write path).
///
/// A rejected value (for example an invalid SEC contact) is reported per name and does not
/// stop the others; a locked vault or an unavailable host aborts the whole import.
///
/// # Errors
///
/// `InvalidArgument` for a name outside [`MAPPINGS`]; `VaultLocked` and host-code errors from
/// `put`.
pub async fn import_selected<S, F, Fut>(
    source: &S,
    prefix: &str,
    selected: &[String],
    put: F,
) -> Result<PersonalBbImportDto, IpcError>
where
    S: CredentialSource + ?Sized,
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
        let value = source
            .read(&format!("{prefix}{}", mapping.pbb_name))
            .and_then(|bytes| text_of(&bytes));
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
pub fn personalbb_scan(state: State<'_, AppState>) -> PersonalBbScanDto {
    scan(
        state.personalbb.as_ref(),
        target_prefix(state.profile.get().copied()),
    )
}

/// Imports the named PersonalBB credentials into the unlocked vault.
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
) -> Result<PersonalBbImportDto, IpcError> {
    if !state.host.status().vault_unlocked {
        return Err(IpcError::VaultLocked);
    }
    let prefix = target_prefix(state.profile.get().copied());
    let host = state.host.clone();
    import_selected(
        state.personalbb.as_ref(),
        prefix,
        &names,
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
                label: "Brazil equities (brapi)".into()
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
        let fake = Fake::new(&[
            ("PersonalBB/BRAPI_TOKEN", "brapi-secret\n"),
            ("PersonalBB/TIINGO_API_KEY", "tiingo-secret"),
            ("PersonalBB/FRED_API_KEY", "fred-secret"),
        ]);
        let puts = Puts::default();
        let out = import_selected(
            &fake,
            PROD_PREFIX,
            &["BRAPI_TOKEN".to_owned(), "FRED_API_KEY".to_owned()],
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
        let fake = Fake::new(&[
            ("PersonalBB/SEC_USER_AGENT", "App someone@example.com"),
            ("PersonalBB/BRAPI_TOKEN", CANARY),
        ]);
        let puts = Puts::default();
        let out = import_selected(
            &fake,
            PROD_PREFIX,
            &["SEC_USER_AGENT".to_owned(), "BRAPI_TOKEN".to_owned()],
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
        let fake = Fake::new(&[("PersonalBB/BRAPI_TOKEN", CANARY)]);
        let locked = import_selected(
            &fake,
            PROD_PREFIX,
            &["BRAPI_TOKEN".to_owned()],
            |_, _, _| std::future::ready(Err(IpcError::VaultLocked)),
        )
        .await;
        assert_eq!(locked.unwrap_err(), IpcError::VaultLocked);
        let puts = Puts::default();
        let unknown = import_selected(
            &fake,
            PROD_PREFIX,
            &["POLYGON_API_KEY".to_owned()],
            recorder(&puts, None),
        )
        .await;
        assert!(matches!(unknown, Err(IpcError::InvalidArgument { .. })));
        assert!(puts.lock().unwrap().is_empty());
    }

    #[tokio::test]
    async fn import_in_a_dev_profile_reads_only_dev_targets() {
        let fake = Fake::new(&[("PersonalBB/BRAPI_TOKEN", CANARY)]);
        let puts = Puts::default();
        let out = import_selected(
            &fake,
            target_prefix(Some(StorageProfile::Test)),
            &["BRAPI_TOKEN".to_owned()],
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
}
