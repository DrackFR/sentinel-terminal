//! SQLite transactional state shared with the encrypted vault.

use std::time::Duration;

use jiff::Timestamp;
use rusqlite::{params, OptionalExtension, TransactionBehavior};
use sentinel_core::{Figi, OpenDataId, ProviderId};

use crate::blocking::Connection;
use crate::config::ensure_parent;
use crate::{StorageConfig, StorageError};

const MIGRATIONS: &[(u32, &str)] = &[(1, include_str!("../../migrations/0001_init.sql"))];

#[derive(Clone)]
pub struct StateStore {
    pub(crate) connection: Connection<rusqlite::Connection>,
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
    pub async fn open(config: &StorageConfig) -> Result<Self, StorageError> {
        let path = config.sqlite_path.clone();
        let connection = Connection::open(move || {
            ensure_parent(&path)?;
            let mut db = rusqlite::Connection::open(path)?;
            db.busy_timeout(Duration::from_secs(5))?;
            let mode: String = db.query_row("PRAGMA journal_mode = WAL", [], |row| row.get(0))?;
            if !mode.eq_ignore_ascii_case("wal") {
                return Err(StorageError::InvalidData("SQLite could not enable WAL"));
            }
            // WAL NORMAL syncs at checkpoints and preserves atomic transactions.
            // Recent commits may be lost after a system crash or power loss.
            db.pragma_update(None, "synchronous", "NORMAL")?;
            db.pragma_update(None, "foreign_keys", true)?;
            migrate(&mut db)?;
            Ok(db)
        })
        .await?;
        Ok(Self { connection })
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

fn migrate(db: &mut rusqlite::Connection) -> Result<(), StorageError> {
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let current: u32 = tx.pragma_query_value(None, "user_version", |row| row.get(0))?;
    if current > MIGRATIONS.last().map_or(0, |&(version, _)| version) {
        return Err(StorageError::InvalidData(
            "SQLite schema is newer than this application",
        ));
    }
    for &(version, sql) in MIGRATIONS {
        if version > current {
            tx.execute_batch(sql)?;
            tx.pragma_update(None, "user_version", version)?;
        }
    }
    Ok(tx.commit()?)
}
