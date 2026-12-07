//! # sentinel-core
//!
//! Pure, deterministic domain layer of Sentinel. This crate sits at the bottom of
//! the unidirectional layer hierarchy (Rule S1): it depends on **no** other
//! workspace crate (apart from its nested proc-macro crate `sentinel-cmd-macro`) and
//! on no UI, HTTP, WebSocket or database library.
//!
//! Modules:
//!
//! - [`bitemporal`]: `(observation_date, known_at, vintage_id)` macro model (Rule D3).
//! - [`ohlcv`] and [`corporate_actions`]: raw bars, dated actions and on-demand
//!   point-in-time adjustment (Rule D3).
//! - [`entity`]: the "Rosetta Stone" identifier graph (Rule D1).
//! - [`freshness`], [`kpi`], [`datahub`]: badges, provenance and DataHub contracts
//!   (Rules S3, S4, D2, D4, D5).
//! - [`provider`]: TET `DataProvider` trait and `provider.toml` manifest schema.
//! - [`commands`] and [`registry`]: the 82-command catalog, grammar parser and the
//!   compile-time validated [`sentinel_cmd`] registry.
//!
//! # `#[sentinel_cmd]` negative cases
//!
//! Unknown codes, mismatching domains and invalid statuses are compile errors:
//!
//! ```compile_fail
//! use sentinel_core::sentinel_cmd;
//! #[sentinel_cmd(code = "NOPE", domain = "CoreNavigation", status = "Planned")]
//! pub struct Nope;
//! ```
//!
//! ```compile_fail
//! use sentinel_core::sentinel_cmd;
//! #[sentinel_cmd(code = "HELP", domain = "SQuantAiCockpit", status = "Planned")]
//! pub struct Help;
//! ```
//!
//! ```compile_fail
//! use sentinel_core::sentinel_cmd;
//! #[sentinel_cmd(code = "HELP", domain = "CoreNavigation", status = "Finished")]
//! pub struct Help;
//! ```

pub mod bitemporal;
pub mod command_status;
pub mod commands;
pub mod corporate_actions;
pub mod datahub;
pub mod entity;
pub mod error;
pub mod freshness;
pub mod kpi;
pub mod ohlcv;
pub mod provider;
pub mod registry;

pub use sentinel_cmd_macro::sentinel_cmd;

pub use bitemporal::{select_pit_series, MacroObservation, PointInTimeQuery, SeriesId, VintageId};
pub use commands::{
    parse_command_input, CommandDescriptor, CommandScope, CommandStatus, CopilotPrefix, Domain,
    ParsedCommand, CANONICAL_COMMANDS,
};
pub use corporate_actions::{
    build_adjustment_schedule, compute_adjusted_ohlcv, AdjustmentFactor, CorporateActionEvent,
    CorporateActionKind, PriceAdjustmentMode,
};
pub use datahub::{
    macro_pit_arrow_schema, ohlcv_arrow_schema, orderbook_delta_arrow_schema,
    parquet_partition_path, quote_snapshot_arrow_schema, AnalyticalBatch, AssetClass,
    DataHubPublisher, DataHubSubscriber, DataHubTopic, MarketTickEnvelope, MarketTickPayload,
    OrderBookDelta, QuoteSnapshot, TopicPolicy,
};
pub use entity::{
    Cnpj, CurrencyCode, Cusip, CvmCode, EntityNode, EntityResolver, ExchangeMic, Figi,
    InstrumentNode, Isin, Lei, OpenDataId, ParentRelationType, ParentRelationship, ResolutionState,
    SanctionsFlag, SanctionsStatus, SecCik, Sedol, VendorTickerMapping,
};
pub use error::CoreError;
pub use freshness::FreshnessBadge;
pub use kpi::{ExtractedKpi, KpiReviewStatus};
pub use ohlcv::RawOhlcvBar;
pub use provider::{
    DataProvider, Protocol, ProviderId, ProviderManifest, ProviderOutput, ProviderRequest,
    RateLimit, RateLimitKind,
};

/// Stable identifier of this layer, surfaced by the desktop boot health stub.
pub const CRATE_ID: &str = "sentinel-core";
