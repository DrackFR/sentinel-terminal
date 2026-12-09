//! The single analytical writer and the provenance of raw bars (SPEC-0003 A3, SA-7 and SA-9).
//!
//! `ParquetWriter` writes the immutable Parquet datasets without opening DuckDB, so a
//! process other than the one holding `analytical.duckdb` can persist data (rule W2).
//! In a production composition only the SPEC-0026 host constructs one (rule W1, enforced
//! by the root `clippy.toml` and `tools/check_w1_writer.py`).

use std::fs::File;
use std::path::{Path, PathBuf};

use arrow_array::RecordBatch;
use arrow_array::{Array, Int64Array};
use jiff::Timestamp;
use parquet::arrow::arrow_reader::ParquetRecordBatchReaderBuilder;
use parquet::arrow::ProjectionMask;
use parquet::file::reader::{FileReader, SerializedFileReader};
use parquet::file::statistics::Statistics;
use sentinel_core::econ_calendar::{CalendarScope, ReleaseEventVersion};
use sentinel_core::fundamentals::{IssuerId, StoredPublication};
use sentinel_core::{
    AssetClass, BarClock, CorporateActionEvent, ExtractedKpi, Figi, MacroObservation, ProviderId,
    RawOhlcvBar, SeriesId,
};

use super::econ_calendar::{self, EconCalendarHead, MacroHead};
use super::fundamentals::{self, ContentVersion, Dataset, Partition, StoredIssuerLink};
use super::partitions;
use crate::{StorageConfig, StorageError};

/// The label column of `raw_ohlcv`.
const TIMESTAMP_NS: &str = "timestamp_ns";

/// Where one batch of raw bars came from, and when it was received (SA-7).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OhlcvProvenance {
    /// Stored per row as `source_provider`.
    pub source_provider: ProviderId,
    /// The knowable-instant rule of these bars (SPEC-0003 A2).
    pub clock: BarClock,
    /// The instant the vendor response was fully received; stored as `captured_at_ns`.
    pub captured_at: Timestamp,
}

/// Label range of every `raw_ohlcv` file of one FIGI.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct OhlcvCoverage {
    pub min_label_ns: i64,
    pub max_label_ns: i64,
    pub files: u32,
}

/// Writes the immutable analytical datasets under one Parquet root.
///
/// It never opens or creates `analytical.duckdb` or `state.sqlite3`, and it never
/// deletes, renames or rewrites an existing `.parquet` file (rules W2 and W4). Every
/// file appears atomically through a no-clobber rename of a temp file in the same
/// folder, so an open reader sees it on its next query (rule W3).
#[derive(Debug, Clone)]
pub struct ParquetWriter {
    parquet_root: PathBuf,
}

impl ParquetWriter {
    /// No I/O and no profile check. For tests and benches.
    pub fn new(parquet_root: impl Into<PathBuf>) -> Self {
        Self::for_store(parquet_root.into())
    }

    /// `AnalyticalStore`'s own delegate writer. It is crate-private and not on the W1
    /// `disallowed-methods` list, so storage needs no `allow` site and passes the
    /// `-F clippy::disallowed_methods` forbid pass (SPEC-0003 A3 W1).
    pub(super) fn for_store(parquet_root: PathBuf) -> Self {
        Self { parquet_root }
    }

    /// The production constructor: the SPEC-0026 host uses only this one.
    pub async fn from_config(config: &StorageConfig) -> Result<Self, StorageError> {
        let config = config.clone();
        tokio::task::spawn_blocking(move || {
            config.verify_isolation()?;
            Ok(Self {
                parquet_root: config.parquet_root,
            })
        })
        .await?
    }

    /// Writes one calendar-year `raw_ohlcv` partition. Bars may be supplied in any order.
    ///
    /// Each row stores `known_at_ns = bar_known_at_ns(bar, provenance.clock)`, the
    /// `source_provider` and the `captured_at_ns` of `provenance`.
    ///
    /// # Errors
    ///
    /// [`StorageError::InvalidInput`], with nothing written, when a bar has no valid
    /// knowable instant under the clock, is still forming (`known_at_ns > captured_at`),
    /// or shares its label with another bar of the call.
    pub async fn write_raw_ohlcv(
        &self,
        figi: &Figi,
        asset_class: AssetClass,
        region: &str,
        provenance: &OhlcvProvenance,
        bars: &[RawOhlcvBar],
    ) -> Result<PathBuf, StorageError> {
        let (root, figi, region, provenance, bars) = (
            self.parquet_root.clone(),
            figi.clone(),
            region.to_owned(),
            provenance.clone(),
            bars.to_vec(),
        );
        tokio::task::spawn_blocking(move || {
            partitions::write_ohlcv(&root, &figi, asset_class, &region, &provenance, bars)
        })
        .await?
    }

    /// Writes one ex-date-year partition. Region is unknown in the canonical event.
    pub async fn write_corporate_actions(
        &self,
        events: &[CorporateActionEvent],
    ) -> Result<PathBuf, StorageError> {
        let (root, events) = (self.parquet_root.clone(), events.to_vec());
        tokio::task::spawn_blocking(move || partitions::write_actions(&root, &events)).await?
    }

    /// Appends one observation-year partition without modifying earlier vintages.
    pub async fn write_macro_vintages(
        &self,
        obs: &[MacroObservation],
    ) -> Result<PathBuf, StorageError> {
        let (root, obs) = (self.parquet_root.clone(), obs.to_vec());
        tokio::task::spawn_blocking(move || partitions::write_macro(&root, &obs)).await?
    }

    pub async fn write_extracted_kpis(
        &self,
        kpis: &[ExtractedKpi],
    ) -> Result<PathBuf, StorageError> {
        let (root, kpis) = (self.parquet_root.clone(), kpis.to_vec());
        tokio::task::spawn_blocking(move || partitions::write_kpis(&root, &kpis)).await?
    }

    /// Content-addressed SHA-256 archival of a retroactively republished payload.
    pub async fn write_immutable_snapshot(
        &self,
        dataset_id: &str,
        payload: &[u8],
    ) -> Result<[u8; 32], StorageError> {
        let (root, dataset_id, payload) = (
            self.parquet_root.clone(),
            dataset_id.to_owned(),
            payload.to_vec(),
        );
        tokio::task::spawn_blocking(move || {
            partitions::write_snapshot(&root, &dataset_id, &payload)
        })
        .await?
    }

    /// Label range over every `raw_ohlcv` file of `figi` (all asset classes, regions and
    /// years), read from the Parquet footer statistics of `timestamp_ns`, or from the
    /// column itself when a footer has no statistics. `None` when no file exists.
    /// Never opens DuckDB.
    pub async fn ohlcv_coverage(&self, figi: &Figi) -> Result<Option<OhlcvCoverage>, StorageError> {
        let (root, figi) = (self.parquet_root.clone(), figi.clone());
        tokio::task::spawn_blocking(move || coverage(&root, &figi)).await?
    }

    /// Appends one `fundamentals_facts` file for `issuer` (append-only, never rewritten).
    ///
    /// `facts` has exactly the input schema
    /// `sentinel_core::fundamentals::fundamental_facts_schema()`; every row belongs to
    /// `issuer`. The writer appends `ingested_at` and `row_sha256`. An identical call is
    /// a no-op (content-addressed file name). Never opens DuckDB.
    ///
    /// # Errors
    ///
    /// [`StorageError::InvalidInput`], with nothing written, for an empty batch, another
    /// schema, or a row of another issuer.
    pub async fn write_fundamental_facts(
        &self,
        issuer: &IssuerId,
        facts: RecordBatch,
        ingested_at: Timestamp,
    ) -> Result<PathBuf, StorageError> {
        let (root, issuer) = (self.parquet_root.clone(), issuer.clone());
        tokio::task::spawn_blocking(move || {
            fundamentals::write(
                &root,
                Dataset::Facts,
                Partition::Issuer(&issuer),
                &facts,
                ingested_at,
            )
        })
        .await?
    }

    /// Appends one `company_profiles` file for `issuer` (input schema
    /// `company_profiles_schema()`). The caller writes only when `content_sha256` differs
    /// from the latest [`Self::company_profile_versions`] entry. Never opens DuckDB.
    pub async fn write_company_profiles(
        &self,
        issuer: &IssuerId,
        profiles: RecordBatch,
        ingested_at: Timestamp,
    ) -> Result<PathBuf, StorageError> {
        let (root, issuer) = (self.parquet_root.clone(), issuer.clone());
        tokio::task::spawn_blocking(move || {
            fundamentals::write(
                &root,
                Dataset::CompanyProfiles,
                Partition::Issuer(&issuer),
                &profiles,
                ingested_at,
            )
        })
        .await?
    }

    /// Appends one `issuer_links` file for `figi` (input schema `issuer_links_schema()`).
    /// Never opens DuckDB.
    pub async fn write_issuer_links(
        &self,
        figi: &Figi,
        links: RecordBatch,
        ingested_at: Timestamp,
    ) -> Result<PathBuf, StorageError> {
        let (root, figi) = (self.parquet_root.clone(), figi.clone());
        tokio::task::spawn_blocking(move || {
            fundamentals::write(
                &root,
                Dataset::IssuerLinks,
                Partition::Figi(&figi),
                &links,
                ingested_at,
            )
        })
        .await?
    }

    /// Every stored publication of `issuer` (one per `(filing_key, vintage_id)`), the
    /// input of `sentinel_core::fundamentals::classify`. A projection read of four
    /// columns from the issuer's Parquet files; **never opens DuckDB** (the host rule).
    pub async fn fundamental_publications(
        &self,
        issuer: &IssuerId,
    ) -> Result<Vec<StoredPublication>, StorageError> {
        let (root, issuer) = (self.parquet_root.clone(), issuer.clone());
        tokio::task::spawn_blocking(move || fundamentals::publications(&root, &issuer)).await?
    }

    /// Every stored `company_profiles` content version of `issuer`, oldest first.
    /// Never opens DuckDB.
    pub async fn company_profile_versions(
        &self,
        issuer: &IssuerId,
    ) -> Result<Vec<ContentVersion>, StorageError> {
        let (root, issuer) = (self.parquet_root.clone(), issuer.clone());
        tokio::task::spawn_blocking(move || fundamentals::profile_versions(&root, &issuer)).await?
    }

    /// Every stored `issuer_links` row of `figi`, oldest first. Never opens DuckDB.
    pub async fn issuer_link_versions(
        &self,
        figi: &Figi,
    ) -> Result<Vec<StoredIssuerLink>, StorageError> {
        let (root, figi) = (self.parquet_root.clone(), figi.clone());
        tokio::task::spawn_blocking(move || fundamentals::link_versions(&root, &figi)).await?
    }

    /// The latest stored vintage of every `(series, observation_date)` of `series`
    /// (greatest `(known_at, vintage_id)`, the point-in-time order), sorted by
    /// `(series_id, observation_date)`: the fold input of a macro sync. A projection read
    /// of six columns of the macro files; **never opens DuckDB**.
    pub async fn macro_heads(&self, series: &[SeriesId]) -> Result<Vec<MacroHead>, StorageError> {
        let (root, series) = (self.parquet_root.clone(), series.to_vec());
        tokio::task::spawn_blocking(move || econ_calendar::macro_heads(&root, &series)).await?
    }

    /// Appends one `econ_calendar` file for the provider of `rows` (append-only, never
    /// rewritten; an identical call is a no-op). The writer appends `content_sha256`
    /// ([`super::econ_calendar_content_sha256`]), `ingested_at` and `row_sha256`. The
    /// caller writes only versions whose `(event_id, content_sha256)` differs from
    /// [`Self::econ_calendar_heads`]. Never opens DuckDB.
    ///
    /// # Errors
    /// [`StorageError::InvalidInput`], with nothing written, for no rows, rows of several
    /// providers, a row failing core validation, or a row known after `ingested_at`.
    pub async fn write_econ_calendar(
        &self,
        rows: &[ReleaseEventVersion],
        ingested_at: Timestamp,
    ) -> Result<PathBuf, StorageError> {
        let (root, rows) = (self.parquet_root.clone(), rows.to_vec());
        tokio::task::spawn_blocking(move || econ_calendar::write(&root, &rows, ingested_at)).await?
    }

    /// The latest stored version of every event of `(provider, scope)`, sorted by
    /// `event_id`. Never opens DuckDB.
    pub async fn econ_calendar_heads(
        &self,
        provider: &ProviderId,
        scope: &CalendarScope,
    ) -> Result<Vec<EconCalendarHead>, StorageError> {
        let (root, provider, scope) = (self.parquet_root.clone(), provider.clone(), scope.clone());
        tokio::task::spawn_blocking(move || econ_calendar::heads(&root, &provider, &scope)).await?
    }
}

fn coverage(root: &Path, figi: &Figi) -> Result<Option<OhlcvCoverage>, StorageError> {
    let files = partitions::paths(
        root,
        partitions::OHLCV,
        i16::MIN,
        i16::MAX,
        &format!("{figi}-"),
    )?;
    let mut range = None;
    for file in &files {
        if let Some((min, max)) = label_range(Path::new(file))? {
            range = Some(merge(range, min, max));
        }
    }
    let files = u32::try_from(files.len())
        .map_err(|_| StorageError::InvalidData("too many raw_ohlcv files for one FIGI"))?;
    Ok(range.map(|(min_label_ns, max_label_ns)| OhlcvCoverage {
        min_label_ns,
        max_label_ns,
        files,
    }))
}

fn merge(range: Option<(i64, i64)>, min: i64, max: i64) -> (i64, i64) {
    range.map_or((min, max), |(low, high)| (low.min(min), high.max(max)))
}

/// `timestamp_ns` range of one file from its footer, or from the column when any
/// non-empty row group lacks min/max statistics.
fn label_range(path: &Path) -> Result<Option<(i64, i64)>, StorageError> {
    let reader = SerializedFileReader::new(File::open(path)?)?;
    let mut range = None;
    for group in reader.metadata().row_groups() {
        if group.num_rows() == 0 {
            continue;
        }
        let column = group
            .columns()
            .iter()
            .find(|column| column.column_path().string() == TIMESTAMP_NS)
            .ok_or(StorageError::InvalidData(
                "raw_ohlcv file without timestamp_ns",
            ))?;
        match column.statistics() {
            Some(Statistics::Int64(stats)) => match (stats.min_opt(), stats.max_opt()) {
                (Some(&min), Some(&max)) => range = Some(merge(range, min, max)),
                _ => return column_range(path),
            },
            _ => return column_range(path),
        }
    }
    Ok(range)
}

fn column_range(path: &Path) -> Result<Option<(i64, i64)>, StorageError> {
    let builder = ParquetRecordBatchReaderBuilder::try_new(File::open(path)?)?;
    let mask = ProjectionMask::columns(builder.parquet_schema(), [TIMESTAMP_NS]);
    let mut range = None;
    for batch in builder.with_projection(mask).build()? {
        let batch = batch?;
        let labels = batch
            .columns()
            .first()
            .and_then(|column| column.as_any().downcast_ref::<Int64Array>())
            .ok_or(StorageError::InvalidData(
                "raw_ohlcv file without timestamp_ns",
            ))?;
        if labels.null_count() > 0 {
            return Err(StorageError::InvalidData(
                "raw_ohlcv file with a null label",
            ));
        }
        for &label in labels.values() {
            range = Some(merge(range, label, label));
        }
    }
    Ok(range)
}
