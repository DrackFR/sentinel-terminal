//! The host quota ledger (SPEC-0026 §0.5.5 "Quota ledger", binding).
//!
//! One ledger per routed provider, in `<data_root>/host/quota/<provider_id>.json`.
//! `used = charged + outstanding_reserved` per period. A job reserves its worst case
//! before it is queued; every wire attempt moves one unit of the job's reservation to
//! `charged` (no limit check) before it is sent, and only an attempt beyond the
//! reservation is limit-checked. Every change is durable before the caller proceeds.
//!
//! **Single writer.** Each ledger sits behind a fair `tokio::sync::Mutex`: operations
//! apply in arrival order, the in-memory counters are owned by whoever holds the lock,
//! and the write runs in `spawn_blocking` while it is held (no `std` lock spans an
//! `.await`). This is the "one task, bounded channel" writer of §0.5.5 expressed as an
//! async lock.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use jiff::Timestamp;
use sentinel_core::shp1::{QUOTA_EXHAUSTED, STORAGE};
use serde::{Deserialize, Serialize};
use tokio::sync::Mutex;

use super::route::RouteProvider;
use super::statefile;

/// Ledger file format version.
pub const LEDGER_VERSION: u32 = 1;
/// Name of the first-boot marker listing the initialised providers.
pub const MARKER: &str = "initialized";
/// Reply code of a reset on a healthy ledger (§0.5.3, issue #90). Host-local constant:
/// the frozen codec has no slot for it, so the desktop matches the string.
pub const QUOTA_RESET_REFUSED: &str = "QUOTA_RESET_REFUSED";

const HOUR_SECS: i64 = 3_600;
const DAY_SECS: i64 = 86_400;

/// Plan limits mirrored from the vendor plans and connector defaults on `main`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Limits {
    /// Requests per UTC hour.
    pub hour: Option<u64>,
    /// Requests per UTC day.
    pub day: Option<u64>,
    /// Requests per UTC calendar month.
    pub month: Option<u64>,
    /// Distinct symbols per UTC calendar month.
    pub month_symbols: Option<usize>,
}

impl Limits {
    /// The limits of `provider`.
    #[must_use]
    pub fn of(provider: RouteProvider) -> Self {
        match provider {
            RouteProvider::Brapi => Self {
                hour: None,
                day: None,
                month: Some(sentinel_providers::brapi::BrapiConfig::default().monthly_budget),
                month_symbols: None,
            },
            RouteProvider::Tiingo => Self {
                hour: Some(50),
                day: Some(1_000),
                month: None,
                month_symbols: Some(500),
            },
            // Yahoo publishes no quota: a self-imposed personal-use ceiling so a runaway
            // client never hammers the unofficial endpoints.
            RouteProvider::Yahoo => Self {
                hour: Some(500),
                day: Some(3_000),
                month: None,
                month_symbols: None,
            },
        }
    }
}

/// Period indexes of an instant (UTC hour, day, month).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
struct Periods {
    hour: i64,
    day: i64,
    month: i64,
}

impl Periods {
    fn at(now: Timestamp) -> Self {
        let secs = now.as_second();
        let date = now.to_zoned_datetime(jiff::tz::TimeZone::UTC).date();
        Self {
            hour: secs.div_euclid(HOUR_SECS),
            day: secs.div_euclid(DAY_SECS),
            month: i64::from(date.year()) * 12 + i64::from(date.month()) - 1,
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
struct Period {
    index: i64,
    charged: u64,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
struct MonthPeriod {
    index: i64,
    charged: u64,
    symbols: BTreeSet<String>,
    symbols_saturated: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct Reservation {
    remaining: u64,
    hour: i64,
    day: i64,
    month: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct ResetEntry {
    at: String,
}

/// The on-disk ledger (`version: 1`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct LedgerFile {
    version: u32,
    provider_id: String,
    seq: u64,
    hour: Period,
    day: Period,
    month: MonthPeriod,
    /// Informational: the sum of `reservations[].remaining` when written.
    outstanding_reserved: u64,
    reservations: BTreeMap<String, Reservation>,
    resets: Vec<ResetEntry>,
}

impl LedgerFile {
    fn zero(provider: RouteProvider, now: Timestamp) -> Self {
        let p = Periods::at(now);
        Self {
            version: LEDGER_VERSION,
            provider_id: provider.id().to_owned(),
            seq: 0,
            hour: Period {
                index: p.hour,
                charged: 0,
            },
            day: Period {
                index: p.day,
                charged: 0,
            },
            month: MonthPeriod {
                index: p.month,
                ..MonthPeriod::default()
            },
            outstanding_reserved: 0,
            reservations: BTreeMap::new(),
            resets: Vec::new(),
        }
    }
}

#[derive(Debug)]
struct Ledger {
    provider: RouteProvider,
    limits: Limits,
    dir: PathBuf,
    /// `None` while fail-closed (counts unknown; nothing is written).
    file: Option<LedgerFile>,
    /// A write failed: refuse new work with `STORAGE` until a write succeeds.
    write_failed: bool,
    /// A clock jump of more than one period forward: refuse the hour and the day.
    jumped: bool,
}

/// Why a reservation or charge was refused.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum QuotaRefusal {
    /// A limit would be crossed, or the ledger is fail-closed.
    Exhausted,
    /// The ledger cannot be written.
    Storage,
}

impl QuotaRefusal {
    /// The reply / job code.
    #[must_use]
    pub const fn code(self) -> &'static str {
        match self {
            Self::Exhausted => QUOTA_EXHAUSTED,
            Self::Storage => STORAGE,
        }
    }
}

impl Ledger {
    /// Rolls periods forward to `now`. A stored period at most one ahead is treated as
    /// current; a larger forward jump refuses the hour and day (never the month).
    fn roll(&mut self, now: Timestamp) {
        let cur = Periods::at(now);
        let Some(file) = self.file.as_mut() else {
            return;
        };
        let mut jumped = false;
        for (period, current) in [(&mut file.hour, cur.hour), (&mut file.day, cur.day)] {
            if period.index < current {
                *period = Period {
                    index: current,
                    charged: 0,
                };
            } else if period.index > current.saturating_add(1) {
                jumped = true;
            }
        }
        if file.month.index < cur.month {
            file.month = MonthPeriod {
                index: cur.month,
                ..MonthPeriod::default()
            };
        }
        self.jumped = jumped;
    }

    fn outstanding(file: &LedgerFile, pick: impl Fn(&Reservation) -> i64, index: i64) -> u64 {
        file.reservations
            .values()
            .filter(|r| pick(r) == index)
            .map(|r| r.remaining)
            .sum()
    }

    /// Whether `extra` more units fit every current limit.
    fn fits(&self, file: &LedgerFile, extra: u64) -> bool {
        let checks = [
            (
                self.limits.hour,
                file.hour.charged,
                Self::outstanding(file, |r| r.hour, file.hour.index),
            ),
            (
                self.limits.day,
                file.day.charged,
                Self::outstanding(file, |r| r.day, file.day.index),
            ),
            (
                self.limits.month,
                file.month.charged,
                Self::outstanding(file, |r| r.month, file.month.index),
            ),
        ];
        checks.iter().all(|&(limit, charged, outstanding)| {
            limit.is_none_or(|limit| {
                charged.saturating_add(outstanding).saturating_add(extra) <= limit
            })
        })
    }

    async fn persist(&mut self) -> Result<(), QuotaRefusal> {
        let Some(file) = self.file.as_mut() else {
            return Err(QuotaRefusal::Exhausted);
        };
        file.seq = file.seq.saturating_add(1);
        file.outstanding_reserved = file.reservations.values().map(|r| r.remaining).sum();
        let bytes = serde_json::to_vec_pretty(file).map_err(|_| QuotaRefusal::Storage)?;
        let (dir, name, seq) = (self.dir.clone(), ledger_name(self.provider), file.seq);
        let result =
            tokio::task::spawn_blocking(move || statefile::replace(&dir, &name, seq, &bytes)).await;
        match result {
            Ok(Ok(())) => {
                self.write_failed = false;
                Ok(())
            }
            _ => {
                self.write_failed = true;
                tracing::error!(provider = self.provider.id(), "quota ledger write failed");
                Err(QuotaRefusal::Storage)
            }
        }
    }
}

fn ledger_name(provider: RouteProvider) -> String {
    format!("{}.json", provider.id())
}

/// What a boot found.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct LedgerBoot {
    /// Providers whose ledger is fail-closed.
    pub fail_closed: Vec<RouteProvider>,
}

/// All quota ledgers of one data root.
#[derive(Debug)]
pub struct QuotaBook {
    ledgers: BTreeMap<RouteProvider, Arc<Mutex<Ledger>>>,
}

#[derive(Debug, Serialize, Deserialize)]
struct Marker {
    providers: Vec<String>,
}

impl QuotaBook {
    /// Opens (and on first boot initialises) the ledgers in `dir`. Blocking.
    ///
    /// # Errors
    /// I/O errors while creating the folder, the zero files or the marker.
    pub fn open_blocking(dir: &Path, now: Timestamp) -> std::io::Result<(Self, LedgerBoot)> {
        statefile::ensure_dir(dir)?;
        statefile::remove_stale_tmp(dir)?;
        let marker_path = dir.join(MARKER);
        let marker: Option<Marker> = statefile::read_optional(&marker_path)?
            .and_then(|bytes| serde_json::from_slice(&bytes).ok());
        let listed: BTreeSet<String> = marker
            .map(|m| m.providers.into_iter().collect())
            .unwrap_or_default();
        let mut boot = LedgerBoot::default();
        let mut ledgers = BTreeMap::new();
        let mut marker_changed = false;
        let mut all = listed.clone();
        for provider in RouteProvider::ALL {
            let name = ledger_name(provider);
            let file = if listed.contains(provider.id()) {
                let loaded = statefile::read_optional(&dir.join(&name))?
                    .and_then(|bytes| serde_json::from_slice::<LedgerFile>(&bytes).ok())
                    .filter(|f| f.version == LEDGER_VERSION && f.provider_id == provider.id());
                match loaded {
                    Some(mut file) => {
                        // Boot after HOST_RESTARTED: leftover reservations are dropped;
                        // their charges stay.
                        if !file.reservations.is_empty() {
                            file.reservations.clear();
                            file.seq = file.seq.saturating_add(1);
                            file.outstanding_reserved = 0;
                            let bytes =
                                serde_json::to_vec_pretty(&file).map_err(std::io::Error::other)?;
                            statefile::replace(dir, &name, file.seq, &bytes)?;
                        }
                        Some(file)
                    }
                    None => {
                        boot.fail_closed.push(provider);
                        None
                    }
                }
            } else {
                let file = LedgerFile::zero(provider, now);
                let bytes = serde_json::to_vec_pretty(&file).map_err(std::io::Error::other)?;
                statefile::replace(dir, &name, 0, &bytes)?;
                all.insert(provider.id().to_owned());
                marker_changed = true;
                Some(file)
            };
            ledgers.insert(
                provider,
                Arc::new(Mutex::new(Ledger {
                    provider,
                    limits: Limits::of(provider),
                    dir: dir.to_path_buf(),
                    file,
                    write_failed: false,
                    jumped: false,
                })),
            );
        }
        if marker_changed {
            let bytes = serde_json::to_vec_pretty(&Marker {
                providers: all.into_iter().collect(),
            })
            .map_err(std::io::Error::other)?;
            statefile::replace(dir, MARKER, 0, &bytes)?;
        }
        Ok((Self { ledgers }, boot))
    }

    fn ledger(&self, provider: RouteProvider) -> Option<&Arc<Mutex<Ledger>>> {
        self.ledgers.get(&provider)
    }

    /// Whether `provider`'s ledger is fail-closed.
    pub async fn is_fail_closed(&self, provider: RouteProvider) -> bool {
        match self.ledger(provider) {
            Some(ledger) => ledger.lock().await.file.is_none(),
            None => true,
        }
    }

    /// Reserves `units` for `job_id` (and, for Tiingo, admits `symbol` into the
    /// month's set) before the job is queued.
    ///
    /// # Errors
    /// [`QuotaRefusal`] with nothing reserved.
    pub async fn reserve(
        &self,
        provider: RouteProvider,
        job_id: &str,
        units: u64,
        symbol: Option<&str>,
        now: Timestamp,
    ) -> Result<(), QuotaRefusal> {
        let ledger = self.ledger(provider).ok_or(QuotaRefusal::Exhausted)?;
        let mut ledger = ledger.lock().await;
        if ledger.write_failed {
            // Probe: a successful write clears the flag.
            ledger.persist().await?;
        }
        ledger.roll(now);
        if ledger.jumped {
            return Err(QuotaRefusal::Exhausted);
        }
        let limits = ledger.limits;
        let Some(file) = ledger.file.as_ref() else {
            return Err(QuotaRefusal::Exhausted);
        };
        if !ledger.fits(file, units) {
            return Err(QuotaRefusal::Exhausted);
        }
        let mut next = file.clone();
        if let (Some(max), Some(symbol)) = (limits.month_symbols, symbol) {
            if next.month.symbols_saturated {
                return Err(QuotaRefusal::Exhausted);
            }
            if !next.month.symbols.contains(symbol) {
                if next.month.symbols.len() >= max {
                    return Err(QuotaRefusal::Exhausted);
                }
                next.month.symbols.insert(symbol.to_owned());
            }
        }
        next.reservations.insert(
            job_id.to_owned(),
            Reservation {
                remaining: units,
                hour: next.hour.index,
                day: next.day.index,
                month: next.month.index,
            },
        );
        let previous = ledger.file.replace(next);
        if let Err(refusal) = ledger.persist().await {
            ledger.file = previous;
            return Err(refusal);
        }
        Ok(())
    }

    /// Charges one wire attempt of `job_id`, durably, before it is sent.
    ///
    /// # Errors
    /// [`QuotaRefusal`]: the attempt must not be sent.
    pub async fn charge(
        &self,
        provider: RouteProvider,
        job_id: &str,
        now: Timestamp,
    ) -> Result<(), QuotaRefusal> {
        let ledger = self.ledger(provider).ok_or(QuotaRefusal::Exhausted)?;
        let mut ledger = ledger.lock().await;
        ledger.roll(now);
        let Some(file) = ledger.file.as_ref() else {
            return Err(QuotaRefusal::Exhausted);
        };
        let mut next = file.clone();
        let reserved = next
            .reservations
            .get_mut(job_id)
            .filter(|r| r.remaining > 0);
        match reserved {
            Some(reservation) => reservation.remaining -= 1,
            None => {
                // Beyond the reservation (a defect guard): limit-checked.
                if ledger.jumped || !ledger.fits(file, 1) {
                    return Err(QuotaRefusal::Exhausted);
                }
            }
        }
        next.hour.charged = next.hour.charged.saturating_add(1);
        next.day.charged = next.day.charged.saturating_add(1);
        next.month.charged = next.month.charged.saturating_add(1);
        let previous = ledger.file.replace(next);
        if let Err(refusal) = ledger.persist().await {
            ledger.file = previous;
            return Err(refusal);
        }
        Ok(())
    }

    /// Refunds one pre-send failure of `job_id` back to its reservation.
    pub async fn refund(&self, provider: RouteProvider, job_id: &str, now: Timestamp) {
        let Some(ledger) = self.ledger(provider) else {
            return;
        };
        let mut ledger = ledger.lock().await;
        ledger.roll(now);
        let Some(file) = ledger.file.as_mut() else {
            return;
        };
        file.hour.charged = file.hour.charged.saturating_sub(1);
        file.day.charged = file.day.charged.saturating_sub(1);
        file.month.charged = file.month.charged.saturating_sub(1);
        if let Some(reservation) = file.reservations.get_mut(job_id) {
            reservation.remaining = reservation.remaining.saturating_add(1);
        }
        let _ = ledger.persist().await;
    }

    /// Releases `job_id`'s unconsumed reservation (job end).
    pub async fn release(&self, provider: RouteProvider, job_id: &str) {
        let Some(ledger) = self.ledger(provider) else {
            return;
        };
        let mut ledger = ledger.lock().await;
        let Some(file) = ledger.file.as_mut() else {
            return;
        };
        if file.reservations.remove(job_id).is_some() {
            let _ = ledger.persist().await;
        }
    }

    /// The supported recovery of a fail-closed ledger (§0.5.5 "Supported reset"):
    /// accepted only while fail-closed; writes a fresh file with every current period
    /// charged at its full limit, so a reset never hands back quota.
    ///
    /// # Errors
    /// [`QUOTA_RESET_REFUSED`] on a healthy ledger, `STORAGE` when the write fails.
    pub async fn reset(&self, provider: RouteProvider, now: Timestamp) -> Result<(), &'static str> {
        let ledger = self.ledger(provider).ok_or(QUOTA_RESET_REFUSED)?;
        let mut ledger = ledger.lock().await;
        if ledger.file.is_some() {
            return Err(QUOTA_RESET_REFUSED);
        }
        let limits = ledger.limits;
        let mut file = LedgerFile::zero(provider, now);
        file.hour.charged = limits.hour.unwrap_or(0);
        file.day.charged = limits.day.unwrap_or(0);
        file.month.charged = limits.month.unwrap_or(0);
        file.month.symbols_saturated = limits.month_symbols.is_some();
        file.resets.push(ResetEntry {
            at: now.to_string(),
        });
        ledger.file = Some(file);
        if ledger.persist().await.is_err() {
            ledger.file = None;
            return Err(STORAGE);
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]
    use super::*;

    fn at(s: &str) -> Timestamp {
        s.parse().unwrap()
    }

    #[tokio::test]
    async fn tiingo_hour_limit_and_reconcile() {
        let dir = tempfile::tempdir().unwrap();
        let now = at("2026-03-03T14:00:00Z");
        let (book, boot) = QuotaBook::open_blocking(dir.path(), now).unwrap();
        assert!(boot.fail_closed.is_empty());
        for i in 0..7 {
            book.reserve(
                RouteProvider::Tiingo,
                &format!("job{i}"),
                7,
                Some("AAPL"),
                now,
            )
            .await
            .unwrap();
        }
        // 49 of 50 reserved: an eighth job does not fit.
        assert_eq!(
            book.reserve(RouteProvider::Tiingo, "job8", 7, Some("AAPL"), now)
                .await,
            Err(QuotaRefusal::Exhausted)
        );
        for i in 0..7 {
            book.charge(RouteProvider::Tiingo, &format!("job{i}"), now)
                .await
                .unwrap();
            book.release(RouteProvider::Tiingo, &format!("job{i}"))
                .await;
        }
        let text = std::fs::read_to_string(dir.path().join("tiingo.json")).unwrap();
        let file: LedgerFile = serde_json::from_str(&text).unwrap();
        assert_eq!(file.hour.charged, 7);
        assert_eq!(file.outstanding_reserved, 0);
        // The next hour starts fresh.
        book.reserve(
            RouteProvider::Tiingo,
            "later",
            7,
            Some("AAPL"),
            at("2026-03-03T15:00:00Z"),
        )
        .await
        .unwrap();
    }

    #[tokio::test]
    async fn fail_closed_until_reset_and_reset_saturates() {
        let dir = tempfile::tempdir().unwrap();
        let now = at("2026-03-03T14:00:00Z");
        drop(QuotaBook::open_blocking(dir.path(), now).unwrap());
        std::fs::write(dir.path().join("tiingo.json"), b"{trunc").unwrap();
        let (book, boot) = QuotaBook::open_blocking(dir.path(), now).unwrap();
        assert_eq!(boot.fail_closed, vec![RouteProvider::Tiingo]);
        assert_eq!(
            book.reserve(
                RouteProvider::Tiingo,
                "j",
                7,
                Some("AAPL"),
                at("2026-05-01T00:00:00Z")
            )
            .await,
            Err(QuotaRefusal::Exhausted)
        );
        // Left untouched while fail-closed.
        assert_eq!(
            std::fs::read(dir.path().join("tiingo.json")).unwrap(),
            b"{trunc"
        );
        // brapi is healthy: a reset is refused and changes nothing.
        let before = std::fs::read(dir.path().join("brapi.json")).unwrap();
        assert_eq!(
            book.reset(RouteProvider::Brapi, now).await,
            Err(QUOTA_RESET_REFUSED)
        );
        assert_eq!(
            std::fs::read(dir.path().join("brapi.json")).unwrap(),
            before
        );
        book.reset(RouteProvider::Tiingo, now).await.unwrap();
        assert_eq!(
            book.reset(RouteProvider::Tiingo, now).await,
            Err(QUOTA_RESET_REFUSED)
        );
        let file: LedgerFile =
            serde_json::from_slice(&std::fs::read(dir.path().join("tiingo.json")).unwrap())
                .unwrap();
        assert_eq!((file.hour.charged, file.day.charged), (50, 1_000));
        assert!(file.month.symbols_saturated);
        assert_eq!(file.resets.len(), 1);
        // Still refused the next day (saturated month), accepted next month.
        assert!(book
            .reserve(
                RouteProvider::Tiingo,
                "j",
                7,
                Some("AAPL"),
                at("2026-03-04T10:00:00Z")
            )
            .await
            .is_err());
        book.reserve(
            RouteProvider::Tiingo,
            "j",
            7,
            Some("AAPL"),
            at("2026-04-01T00:00:00Z"),
        )
        .await
        .unwrap();
    }

    #[tokio::test]
    async fn the_501st_symbol_of_a_month_is_refused() {
        let dir = tempfile::tempdir().unwrap();
        let mut now = at("2026-03-01T00:00:00Z");
        let (book, _) = QuotaBook::open_blocking(dir.path(), now).unwrap();
        for i in 0..500 {
            book.reserve(
                RouteProvider::Tiingo,
                &format!("j{i}"),
                1,
                Some(&format!("S{i}")),
                now,
            )
            .await
            .unwrap();
            book.release(RouteProvider::Tiingo, &format!("j{i}")).await;
            now = now
                .checked_add(jiff::SignedDuration::from_secs(3_600))
                .unwrap();
        }
        assert_eq!(
            book.reserve(RouteProvider::Tiingo, "x", 1, Some("S500"), now)
                .await,
            Err(QuotaRefusal::Exhausted)
        );
        book.reserve(RouteProvider::Tiingo, "y", 1, Some("S3"), now)
            .await
            .unwrap();
    }
}
