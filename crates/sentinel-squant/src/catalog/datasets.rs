//! Dataset read contract (SPEC-0015 §4.3) and the dataset probe given to the compiler.

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};

/// Datasets the query layer reads (never writes).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DatasetId {
    /// Raw OHLCV bars (`known_at_ns`).
    RawOhlcv,
    /// Dated corporate actions (`known_at`).
    CorporateActions,
    /// Bitemporal macro vintages (`known_at`, `realtime_end`).
    MacroPitVintages,
    /// Extracted KPIs (PIT-safe only once a `known_at` column exists).
    ExtractedKpis,
    /// Fundamentals vintages (optional).
    FundamentalsPit,
    /// Instrument/entity reference map (optional).
    EntityMap,
    /// Index membership intervals (optional).
    IndexMembershipPit,
    /// Consensus/guidance estimate snapshots (optional, A1).
    EstimatesPit,
    /// Fund/entity holdings disclosures (optional, A1).
    HoldingsPit,
    /// Curated peer lists (optional, A1).
    Peers,
    /// Project portfolios materialised by the worker as an Arrow input table (A1).
    Portfolios,
}

impl DatasetId {
    /// Every dataset.
    pub const ALL: [DatasetId; 11] = [
        DatasetId::RawOhlcv,
        DatasetId::CorporateActions,
        DatasetId::MacroPitVintages,
        DatasetId::ExtractedKpis,
        DatasetId::FundamentalsPit,
        DatasetId::EntityMap,
        DatasetId::IndexMembershipPit,
        DatasetId::EstimatesPit,
        DatasetId::HoldingsPit,
        DatasetId::Peers,
        DatasetId::Portfolios,
    ];

    /// Directory / dataset name.
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::RawOhlcv => "raw_ohlcv",
            Self::CorporateActions => "corporate_actions",
            Self::MacroPitVintages => "macro_pit_vintages",
            Self::ExtractedKpis => "extracted_kpis",
            Self::FundamentalsPit => "fundamentals_pit",
            Self::EntityMap => "entity_map",
            Self::IndexMembershipPit => "index_membership_pit",
            Self::EstimatesPit => "estimates_pit",
            Self::HoldingsPit => "holdings_pit",
            Self::Peers => "peers",
            Self::Portfolios => "portfolios",
        }
    }

    /// Parses a dataset name.
    #[must_use]
    pub fn parse(s: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|d| d.name() == s)
    }

    /// Point-in-time column (Int64 ns UTC in every Parquet dataset).
    #[must_use]
    pub const fn pit_column(self) -> Option<&'static str> {
        match self {
            Self::RawOhlcv => Some("known_at_ns"),
            Self::ExtractedKpis | Self::Portfolios => None,
            _ => Some("known_at"),
        }
    }

    /// `true` for datasets that are read from Parquet under `<parquet_root>/<name>/**`.
    #[must_use]
    pub const fn is_parquet(self) -> bool {
        !matches!(self, Self::Portfolios)
    }

    /// Key columns as written by `sentinel-storage` / future writers (§4.3).
    #[must_use]
    pub const fn key_columns(self) -> &'static [&'static str] {
        match self {
            Self::RawOhlcv => &[
                "figi",
                "timestamp_ns",
                "open",
                "high",
                "low",
                "close",
                "volume",
                "known_at_ns",
            ],
            Self::CorporateActions => &[
                "figi",
                "kind",
                "ex_date",
                "record_date",
                "pay_date",
                "known_at",
                "ratio_numerator",
                "ratio_denominator",
                "cash_amount",
                "currency",
                "source_provider",
            ],
            Self::MacroPitVintages => &[
                "series_id",
                "observation_date",
                "known_at",
                "realtime_end",
                "vintage_id",
                "value",
                "is_preliminary",
                "source_provider",
                "snapshot_sha256",
            ],
            Self::ExtractedKpis => &[
                "entity",
                "metric",
                "value",
                "unit",
                "source_file_hash",
                "literal_quote",
                "page_number",
                "document_uri",
                "review_status",
            ],
            Self::FundamentalsPit => &[
                "open_data_id",
                "metric",
                "period_end",
                "fiscal_period",
                "fiscal_year",
                "value",
                "unit",
                "currency",
                "vintage_id",
                "source_provider",
                "known_at",
            ],
            Self::EntityMap => &[
                "figi",
                "open_data_id",
                "lei",
                "isin",
                "mic",
                "asset_class",
                "country",
                "currency",
                "sector",
                "name",
                "valid_from",
                "valid_to",
                "known_at",
            ],
            Self::IndexMembershipPit => &["index_id", "figi", "valid_from", "valid_to", "known_at"],
            Self::EstimatesPit => &[
                "open_data_id",
                "figi",
                "metric",
                "fiscal_year",
                "fiscal_period",
                "period_end",
                "source",
                "mean",
                "median",
                "high",
                "low",
                "count",
                "std",
                "unit",
                "currency",
                "vintage_id",
                "source_provider",
                "known_at",
            ],
            Self::HoldingsPit => &[
                "holder_id",
                "figi",
                "report_date",
                "quantity",
                "weight",
                "market_value",
                "currency",
                "vintage_id",
                "source_provider",
                "known_at",
            ],
            Self::Peers => &[
                "figi",
                "peer_figi",
                "scheme",
                "rank",
                "valid_from",
                "valid_to",
                "source_provider",
                "known_at",
            ],
            Self::Portfolios => &["portfolio", "figi", "quantity", "weight", "effective_date"],
        }
    }
}

/// What the probe found for one dataset.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct DatasetInfo {
    /// Column names present (superset of the key columns is allowed).
    pub columns: BTreeSet<String>,
    /// Schema fingerprint reported by the probe (informational).
    pub fingerprint: Option<String>,
}

/// Result of `DatasetRegistry::probe(parquet_root)` (Python side); built directly by tests.
///
/// `saved_universes` maps a saved universe name to its SQQ universe-expression text
/// (`universes/<name>.sqq` of the active project), supplied by the host so the compiler
/// stays free of I/O.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct DatasetProbe {
    /// Datasets present in the store.
    pub datasets: BTreeMap<DatasetId, DatasetInfo>,
    /// Saved universes available to `saved(...)`.
    pub saved_universes: BTreeMap<String, String>,
}

impl DatasetProbe {
    /// Whether a dataset is present.
    #[must_use]
    pub fn has(&self, d: DatasetId) -> bool {
        self.datasets.contains_key(&d)
    }

    /// Whether a dataset is present with the given column.
    #[must_use]
    pub fn has_column(&self, d: DatasetId, col: &str) -> bool {
        self.datasets
            .get(&d)
            .is_some_and(|i| i.columns.contains(col))
    }

    /// Adds a dataset with exactly its key columns.
    #[must_use]
    pub fn with(mut self, d: DatasetId) -> Self {
        self.datasets.insert(
            d,
            DatasetInfo {
                columns: d.key_columns().iter().map(|c| (*c).to_owned()).collect(),
                fingerprint: None,
            },
        );
        self
    }

    /// Adds an extra column to a present dataset.
    #[must_use]
    pub fn with_column(mut self, d: DatasetId, col: &str) -> Self {
        if let Some(info) = self.datasets.get_mut(&d) {
            info.columns.insert(col.to_owned());
        }
        self
    }

    /// Removes a dataset.
    #[must_use]
    pub fn without(mut self, d: DatasetId) -> Self {
        self.datasets.remove(&d);
        self
    }

    /// Today's production store: the four datasets that have writers (`extracted_kpis` without
    /// `known_at`).
    #[must_use]
    pub fn production_today() -> Self {
        Self::default()
            .with(DatasetId::RawOhlcv)
            .with(DatasetId::CorporateActions)
            .with(DatasetId::MacroPitVintages)
            .with(DatasetId::ExtractedKpis)
    }

    /// Every dataset present (test fixture): `extracted_kpis` with `known_at`, entity-keyed
    /// datasets with a nullable `figi` column.
    #[must_use]
    pub fn all_present() -> Self {
        let mut p = Self::default();
        for d in DatasetId::ALL {
            p = p.with(d);
        }
        p.with_column(DatasetId::ExtractedKpis, "known_at")
            .with_column(DatasetId::FundamentalsPit, "figi")
    }
}
