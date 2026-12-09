//! Minimal `VaultHost` (SPEC-0026 §4.5.1, §0.5.7): the sole holder of the unlocked vault.
//!
//! The vault starts locked at every boot. Every borrow takes one permit of `in_flight`,
//! clones the `Vault` under a short `std::sync::RwLock` guard (never held across
//! `.await`) and drops the clone before releasing the permit. `lock()` clears the slot,
//! then acquires every permit, so the last clone (and its key) is dropped and zeroized
//! before it returns. Secrets are read per call and never cached in plaintext.

use std::sync::{Arc, PoisonError, RwLock};

use sentinel_core::ProviderId;
use sentinel_storage::{
    SecretBytes, SecretMetadata, SecretString, StateStore, StorageError, Vault,
};
use tokio::sync::Semaphore;

use crate::error::HostError;

const MAX_PERMITS: u32 = 1_024;

/// The host's vault holder.
pub struct VaultHost {
    state: StateStore,
    vault: RwLock<Option<Vault>>,
    in_flight: Arc<Semaphore>,
}

impl std::fmt::Debug for VaultHost {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("VaultHost")
            .field("unlocked", &self.is_unlocked())
            .finish_non_exhaustive()
    }
}

impl VaultHost {
    /// A locked vault holder over `state`.
    #[must_use]
    pub fn new(state: StateStore) -> Self {
        Self {
            state,
            vault: RwLock::new(None),
            in_flight: Arc::new(Semaphore::new(MAX_PERMITS as usize)),
        }
    }

    /// Unlocks with a passphrase (zeroized on drop).
    ///
    /// # Errors
    /// The storage refusal (wrong key, empty passphrase, ...).
    pub async fn unlock_passphrase(&self, passphrase: SecretString) -> Result<(), HostError> {
        let vault = Vault::open(&self.state, passphrase).await?;
        self.install(vault);
        Ok(())
    }

    /// Unlocks with 32 bytes of key material (zeroized on drop).
    ///
    /// # Errors
    /// The storage refusal.
    pub async fn unlock_key_material(&self, material: SecretBytes) -> Result<(), HostError> {
        let vault = Vault::open_with_key_material(&self.state, material).await?;
        self.install(vault);
        Ok(())
    }

    fn install(&self, vault: Vault) {
        *self.vault.write().unwrap_or_else(PoisonError::into_inner) = Some(vault);
    }

    /// Locks: no new borrow can start, and every running borrow has ended on return.
    pub async fn lock(&self) {
        let old = self
            .vault
            .write()
            .unwrap_or_else(PoisonError::into_inner)
            .take();
        drop(old);
        if let Ok(all) = self.in_flight.acquire_many(MAX_PERMITS).await {
            drop(all);
        }
    }

    /// Whether the vault is unlocked.
    #[must_use]
    pub fn is_unlocked(&self) -> bool {
        self.vault
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .is_some()
    }

    async fn borrow(&self) -> Result<(tokio::sync::OwnedSemaphorePermit, Vault), HostError> {
        let permit = Arc::clone(&self.in_flight)
            .acquire_owned()
            .await
            .map_err(|_| HostError::Internal("vault permits closed"))?;
        let vault = self
            .vault
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
            .ok_or(HostError::VaultLocked)?;
        Ok((permit, vault))
    }

    /// Stores a secret.
    ///
    /// # Errors
    /// [`HostError::VaultLocked`] or the storage error.
    pub async fn put_secret(
        &self,
        provider_id: &ProviderId,
        key_name: &str,
        secret: SecretString,
    ) -> Result<(), HostError> {
        let (permit, vault) = self.borrow().await?;
        let result = vault.put_secret(provider_id, key_name, secret).await;
        drop(vault);
        drop(permit);
        Ok(result?)
    }

    /// Deletes a secret.
    ///
    /// # Errors
    /// [`HostError::VaultLocked`] or the storage error.
    pub async fn delete_secret(
        &self,
        provider_id: &ProviderId,
        key_name: &str,
    ) -> Result<(), HostError> {
        let (permit, vault) = self.borrow().await?;
        let result = vault.delete_secret(provider_id, key_name).await;
        drop(vault);
        drop(permit);
        Ok(result?)
    }

    /// Secret metadata (never values).
    ///
    /// # Errors
    /// [`HostError::VaultLocked`] or the storage error.
    pub async fn list_metadata(&self) -> Result<Vec<SecretMetadata>, HostError> {
        let (permit, vault) = self.borrow().await?;
        let result = vault.list_secret_metadata().await;
        drop(vault);
        drop(permit);
        Ok(result?)
    }

    /// Internal-only key read (never exposed over IPC). `Ok(None)` when absent.
    ///
    /// # Errors
    /// [`HostError::VaultLocked`] or the storage error.
    pub(crate) async fn get_secret_internal(
        &self,
        provider_id: &ProviderId,
        key_name: &str,
    ) -> Result<Option<SecretString>, HostError> {
        let (permit, vault) = self.borrow().await?;
        let result: Result<Option<SecretString>, StorageError> =
            vault.get_secret(provider_id, key_name).await;
        drop(vault);
        drop(permit);
        Ok(result?)
    }
}
