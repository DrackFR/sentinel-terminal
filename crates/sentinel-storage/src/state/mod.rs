//! SQLite transactional state shared with the encrypted vault.

mod open;
mod rosetta;

use std::path::PathBuf;

use jiff::Timestamp;
use rusqlite::{params, OptionalExtension, TransactionBehavior};
use sentinel_core::{Figi, OpenDataId, ProviderId};

use crate::blocking::Connection;
use crate::housekeeping::BackupReport;
use crate::profile::StorageProfile;
use crate::{StorageConfig, StorageError};

pub(crate) use open::{lock_path, try_lock, LockMode, StateDb, APPLICATION_ID};
pub use rosetta::{IdentifierCandidate, IdentifierQuery, RosettaReader};

const MIGRATIONS: &[(u32, &str)] = &[
    (1, include_str!("../../migrations/0001_init.sql")),
    (
        2,
        include_str!("../../migrations/0002_vault_v2_and_meta.sql"),
    ),
    (
        3,
        include_str!("../../migrations/0003_rosetta_entity_master.sql"),
    ),
    (4, include_str!("../../migrations/0004_user_state.sql")),
];

/// The version of the last migration this binary knows.
pub(crate) fn latest_version() -> u32 {
    MIGRATIONS.last().map_or(0, |&(version, _)| version)
}

#[derive(Clone)]
pub struct StateStore {
    pub(crate) connection: Connection<StateDb>,
    pub(crate) profile: StorageProfile,
    pub(crate) sqlite_path: PathBuf,
}

/// An identifier already normalized by the core domain layer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WatchlistItem {
    Figi(Figi),
    OpenData(OpenDataId),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LayoutProfile {
    Widescreen,
    SuperUltrawide,
}

impl LayoutProfile {
    fn as_str(self) -> &'static str {
        match self {
            Self::Widescreen => "16:9",
            Self::SuperUltrawide => "32:9",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IngestionJob {
    pub job_id: String,
    pub provider_id: ProviderId,
    pub status: String,
    pub updated_at: Timestamp,
}

impl StateStore {
    /// Opens the state database under `config` (SPEC-0027 §4.3): the isolation check, a
    /// shared lock, the unfinished-restore and damaged-state checks, a read-only probe of
    /// the identity and profile marker, then (under an exclusive lock, once) a
    /// pre-migration copy and the migrations.
    ///
    /// # Errors
    ///
    /// Among others: [`StorageError::ProfileRefused`], [`StorageError::StoreBusy`],
    /// [`StorageError::RestoreUnfinished`], [`StorageError::DamagedState`],
    /// [`StorageError::ForeignDatabase`] and [`StorageError::ProfileMismatch`], each with
    /// nothing written.
    pub async fn open(config: &StorageConfig) -> Result<Self, StorageError> {
        Self::open_with(config, MIGRATIONS).await
    }

    pub(crate) async fn open_with(
        config: &StorageConfig,
        migrations: &'static [(u32, &'static str)],
    ) -> Result<Self, StorageError> {
        let (profile, sqlite_path) = (config.profile(), config.sqlite_path.clone());
        let config = config.clone();
        let connection = Connection::open(move || open::open_state(&config, migrations)).await?;
        Ok(Self {
            connection,
            profile,
            sqlite_path,
        })
    }

    /// The daily backup (SPEC-0027 §4.10): recovers leftovers, `VACUUM INTO` a work folder,
    /// validates the copy against itself, installs it as `backups/<day>` (the day is never
    /// left without a set) and prunes by retention. Scheduling belongs to the desktop.
    ///
    /// # Errors
    ///
    /// I/O and SQLite errors; [`StorageError::InvalidData`] when the copy fails validation
    /// (the work folder is then removed and the previous set stays).
    pub async fn backup_now(&self, day: jiff::civil::Date) -> Result<BackupReport, StorageError> {
        crate::housekeeping::backup_now(self, day).await
    }

    pub async fn create_watchlist(&self, name: &str) -> Result<i64, StorageError> {
        let name = name.to_owned();
        self.connection
            .run(move |db| {
                db.execute(
                    "INSERT INTO watchlists (name) VALUES (?) ON CONFLICT (name) DO NOTHING",
                    [&name],
                )?;
                Ok(
                    db.query_row("SELECT id FROM watchlists WHERE name = ?", [&name], |row| {
                        row.get(0)
                    })?,
                )
            })
            .await
    }

    pub async fn add_watchlist_item(
        &self,
        watchlist: i64,
        item: WatchlistItem,
    ) -> Result<(), StorageError> {
        self.connection
            .run(move |db| {
                let (kind, id) = match &item {
                    WatchlistItem::Figi(figi) => ("figi", figi.as_str()),
                    WatchlistItem::OpenData(id) => ("opendata", id.as_str()),
                };
                db.execute(
                    "INSERT INTO watchlist_items (watchlist_id, id_type, canonical_id)
                 VALUES (?, ?, ?) ON CONFLICT (watchlist_id, id_type, canonical_id) DO NOTHING",
                    params![watchlist, kind, id],
                )?;
                Ok(())
            })
            .await
    }

    pub async fn watchlist_items(
        &self,
        watchlist: i64,
    ) -> Result<Vec<WatchlistItem>, StorageError> {
        self.connection.run(move |db| {
            let mut stmt = db.prepare_cached(
                "SELECT id_type, canonical_id FROM watchlist_items WHERE watchlist_id = ? ORDER BY id_type, canonical_id",
            )?;
            let mut rows = stmt.query([watchlist])?;
            let mut items = Vec::new();
            while let Some(row) = rows.next()? {
                let kind: String = row.get(0)?;
                let id: String = row.get(1)?;
                items.push(match kind.as_str() {
                    "figi" => WatchlistItem::Figi(Figi::parse(&id)?),
                    "opendata" => WatchlistItem::OpenData(OpenDataId::parse(&id)?),
                    _ => return Err(StorageError::InvalidData("unknown canonical watchlist identifier type")),
                });
            }
            Ok(items)
        }).await
    }

    pub async fn put_workspace_layout(
        &self,
        name: &str,
        profile: LayoutProfile,
        layout_json: &str,
    ) -> Result<(), StorageError> {
        let (name, layout_json) = (name.to_owned(), layout_json.to_owned());
        self.connection
            .run(move |db| {
                db.execute(
                    "INSERT INTO workspace_layouts (name, profile, layout_json) VALUES (?, ?, ?)
                 ON CONFLICT (name, profile) DO UPDATE SET layout_json = excluded.layout_json",
                    params![name, profile.as_str(), layout_json],
                )?;
                Ok(())
            })
            .await
    }

    pub async fn workspace_layout(
        &self,
        name: &str,
        profile: LayoutProfile,
    ) -> Result<Option<String>, StorageError> {
        let name = name.to_owned();
        self.connection
            .run(move |db| {
                Ok(db
                    .query_row(
                        "SELECT layout_json FROM workspace_layouts WHERE name = ? AND profile = ?",
                        params![name, profile.as_str()],
                        |row| row.get(0),
                    )
                    .optional()?)
            })
            .await
    }

    pub async fn put_ingestion_job(&self, job: IngestionJob) -> Result<(), StorageError> {
        self.connection.run(move |db| {
            db.execute(
                "INSERT INTO ingestion_jobs (job_id, provider_id, status, updated_at) VALUES (?, ?, ?, ?)
                 ON CONFLICT (job_id) DO UPDATE SET provider_id = excluded.provider_id,
                 status = excluded.status, updated_at = excluded.updated_at",
                params![job.job_id, job.provider_id.as_str(), job.status, job.updated_at.to_string()],
            )?;
            Ok(())
        }).await
    }

    pub async fn ingestion_job(&self, job_id: &str) -> Result<Option<IngestionJob>, StorageError> {
        let job_id = job_id.to_owned();
        self.connection
            .run(move |db| {
                let record: Option<(String, String, String)> = db.query_row(
                "SELECT provider_id, status, updated_at FROM ingestion_jobs WHERE job_id = ?",
                [&job_id],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
            ).optional()?;
                record
                    .map(|(provider_id, status, updated_at)| {
                        Ok(IngestionJob {
                            job_id,
                            provider_id: ProviderId::new(provider_id)?,
                            status,
                            updated_at: updated_at.parse()?,
                        })
                    })
                    .transpose()
            })
            .await
    }

    /// Boot sweep of the SPEC-0026 host (SPEC-0003 A3.1): sets `status = new_status` and
    /// `updated_at = at` on every `ingestion_jobs` row whose status is `queued` or
    /// `running`, and returns the number of rows changed.
    ///
    /// Each transaction is `BEGIN IMMEDIATE` and changes at most 500 rows (rule W5: a
    /// routine write), so a normal sweep is one transaction and a larger one is split.
    /// A sweep cut short leaves only rows that the next sweep picks up again.
    ///
    /// # Errors
    ///
    /// [`StorageError::InvalidInput`], with nothing changed, unless `new_status` matches
    /// `^failed:[A-Z_]{1,32}$`.
    pub async fn fail_unfinished_ingestion_jobs(
        &self,
        new_status: &str,
        at: Timestamp,
    ) -> Result<usize, StorageError> {
        const ROUTINE_BATCH_ROWS: u16 = 500;
        let code = new_status.strip_prefix("failed:").unwrap_or_default();
        if code.is_empty()
            || code.len() > 32
            || !code
                .bytes()
                .all(|byte| byte.is_ascii_uppercase() || byte == b'_')
        {
            return Err(StorageError::InvalidInput(
                "ingestion job status must match failed:<CODE>",
            ));
        }
        let (status, at) = (new_status.to_owned(), at.to_string());
        self.connection
            .run(move |db| {
                let mut changed = 0;
                loop {
                    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
                    let rows = tx.execute(
                        "UPDATE ingestion_jobs SET status = ?1, updated_at = ?2
                         WHERE job_id IN (SELECT job_id FROM ingestion_jobs
                                          WHERE status IN ('queued', 'running') LIMIT ?3)",
                        params![status, at, ROUTINE_BATCH_ROWS],
                    )?;
                    tx.commit()?;
                    changed += rows;
                    if rows < usize::from(ROUTINE_BATCH_ROWS) {
                        return Ok(changed);
                    }
                }
            })
            .await
    }

    /// Upserts one user-state entry (`value_json` must be valid JSON; the table checks it).
    ///
    /// # Errors
    ///
    /// SQLite errors (including a `CHECK` failure for an out-of-range name or invalid JSON).
    pub async fn put_user_state(
        &self,
        ns: &str,
        key: &str,
        value_json: &str,
        updated_at: Timestamp,
    ) -> Result<(), StorageError> {
        let (ns, key, value_json) = (ns.to_owned(), key.to_owned(), value_json.to_owned());
        let updated_at = updated_at.to_string();
        self.connection
            .run(move |db| {
                db.execute(
                    "INSERT INTO user_state (ns, key, value_json, updated_at) VALUES (?, ?, ?, ?)
                 ON CONFLICT (ns, key) DO UPDATE SET value_json = excluded.value_json,
                 updated_at = excluded.updated_at",
                    params![ns, key, value_json, updated_at],
                )?;
                Ok(())
            })
            .await
    }

    /// One user-state entry (`None` when absent).
    ///
    /// # Errors
    ///
    /// SQLite errors.
    pub async fn user_state(&self, ns: &str, key: &str) -> Result<Option<String>, StorageError> {
        let (ns, key) = (ns.to_owned(), key.to_owned());
        self.connection
            .run(move |db| {
                Ok(db
                    .query_row(
                        "SELECT value_json FROM user_state WHERE ns = ? AND key = ?",
                        params![ns, key],
                        |row| row.get(0),
                    )
                    .optional()?)
            })
            .await
    }

    /// Deletes one user-state entry; `true` when a row was removed.
    ///
    /// # Errors
    ///
    /// SQLite errors.
    pub async fn delete_user_state(&self, ns: &str, key: &str) -> Result<bool, StorageError> {
        let (ns, key) = (ns.to_owned(), key.to_owned());
        self.connection
            .run(move |db| {
                Ok(db.execute(
                    "DELETE FROM user_state WHERE ns = ? AND key = ?",
                    params![ns, key],
                )? > 0)
            })
            .await
    }

    /// Every entry of a namespace as `(key, value_json, updated_at)`, ordered by key.
    ///
    /// # Errors
    ///
    /// SQLite errors.
    pub async fn list_user_state(
        &self,
        ns: &str,
    ) -> Result<Vec<(String, String, String)>, StorageError> {
        let ns = ns.to_owned();
        self.connection
            .run(move |db| {
                let mut stmt = db.prepare(
                    "SELECT key, value_json, updated_at FROM user_state WHERE ns = ? ORDER BY key",
                )?;
                let rows = stmt
                    .query_map(params![ns], |row| {
                        Ok((row.get(0)?, row.get(1)?, row.get(2)?))
                    })?
                    .collect::<Result<Vec<_>, _>>()?;
                Ok(rows)
            })
            .await
    }

    pub async fn put_provider_entitlement(
        &self,
        provider: &ProviderId,
        entitlement: &str,
        enabled: bool,
    ) -> Result<(), StorageError> {
        let (provider, entitlement) = (provider.clone(), entitlement.to_owned());
        self.connection.run(move |db| {
            db.execute(
                "INSERT INTO provider_entitlements (provider_id, entitlement, enabled) VALUES (?, ?, ?)
                 ON CONFLICT (provider_id, entitlement) DO UPDATE SET enabled = excluded.enabled",
                params![provider.as_str(), entitlement, enabled],
            )?;
            Ok(())
        }).await
    }

    pub async fn provider_entitlement(
        &self,
        provider: &ProviderId,
        entitlement: &str,
    ) -> Result<Option<bool>, StorageError> {
        let (provider, entitlement) = (provider.clone(), entitlement.to_owned());
        self.connection.run(move |db| {
            Ok(db.query_row(
                "SELECT enabled FROM provider_entitlements WHERE provider_id = ? AND entitlement = ?",
                params![provider.as_str(), entitlement],
                |row| row.get(0),
            ).optional()?)
        }).await
    }
}
