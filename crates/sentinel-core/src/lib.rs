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
//! - [`rosetta`]: point-in-time entity resolution policy, in-memory index and ports (SPEC-0025).
//! - [`freshness`], [`kpi`], [`datahub`]: badges and per-topic freshness policy,
//!   provenance, and DataHub contracts (topics, payloads, envelope validation, Arrow
//!   schemas and builders, recorder partitioning, the object-safe sink) (Rules S3, S4,
//!   D1, D2, D4, D5).
//! - [`macro_catalog`] and [`econ_calendar`]: the closed `ECO`/`ECAL` macro catalog and
//!   the lean SPEC-0031 calendar subset (schedule, rows, Arrow contract, IBGE keys,
//!   `display_state`, `revision_marker`) of vertical slice 3.
//! - [`provider`]: TET `DataProvider` trait and `provider.toml` manifest schema.
//! - [`commands`], [`registry`] and [`command_status`]: the 216-command catalog, grammar
//!   parser, the compile-time validated [`sentinel_cmd`] registry and the Architect-owned
//!   command-status table.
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
pub mod board_wire;
pub mod breadth_wire;
pub mod calendar;
pub mod charts;
pub mod command_status;
pub mod commands;
pub mod company_wire;
pub mod corporate_actions;
pub mod datahub;
pub mod derivs_wire;
pub mod econ_calendar;
pub mod entity;
pub mod equity;
pub mod error;
pub mod events_wire;
pub mod fedtone;
pub mod freshness;
pub mod fundamentals;
pub mod funds_wire;
pub mod fxmath;
pub mod kpi;
pub mod macro_catalog;
pub mod macro_lab;
pub mod mcp_wire;
pub mod news;
pub mod ohlcv;
pub mod portfolio_calc;
pub mod portfolio_wire;
pub mod pricing;
pub mod provider;
pub mod quant;
pub mod rates_br;
pub mod registry;
pub mod research_wire;
pub mod returns;
pub mod rosetta;
pub mod shp1;
pub mod squant_wire;
pub mod tools;
pub mod utility;
pub mod valuation;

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
    orderbook_snapshot_arrow_schema, parquet_partition_path, perp_stats_arrow_schema,
    quote_snapshot_arrow_schema, stream_book_delta_arrow_schema, stream_book_snapshot_arrow_schema,
    stream_partition_path, stream_perp_stats_arrow_schema, stream_status_arrow_schema,
    stream_trade_arrow_schema, trade_tick_arrow_schema, AnalyticalBatch, AssetClass, BookLevel,
    BookSide, DataHubPublisher, DataHubSink, DataHubSubscriber, DataHubTopic, FundingRate,
    InstrumentKey, MarketId, MarketTickEnvelope, MarketTickPayload, NewsChannel, OrderBookDelta,
    OrderBookSnapshot, PerpStatsUpdate, QuoteSnapshot, SinkPublisher, StreamDataset, StreamState,
    StreamStatusUpdate, SubscriptionId, TopicPolicy, TradeSide, TradeTick, VenueInstrumentKey,
    VenueSymbol, ARROW_ONLY_ROW_THRESHOLD,
};
pub use entity::{
    Cnpj, CurrencyCode, Cusip, CvmCode, EntityNode, EntityResolver, ExchangeMic, Figi,
    InstrumentNode, Isin, Lei, OpenDataId, ParentRelationType, ParentRelationship, ResolutionState,
    SanctionsFlag, SanctionsStatus, SecCik, Sedol, VendorTickerMapping,
};
pub use error::CoreError;
pub use freshness::{FreshnessBadge, FreshnessPolicy};
pub use kpi::{ExtractedKpi, KpiReviewStatus};
pub use ohlcv::RawOhlcvBar;
pub use ohlcv::{bar_known_at_ns, BarClock};
pub use provider::{
    is_personal_use_provider_id, DataProvider, Protocol, ProviderId, ProviderManifest,
    ProviderOutput, ProviderRequest, RateLimit, RateLimitKind, UseClass,
    PERSONAL_USE_ENTITLEMENT_ID, PERSONAL_USE_METADATA_VALUE, PERSONAL_USE_PROVIDERS,
    USE_CLASS_METADATA_KEY,
};
pub use rosetta::{
    classify_exchange_token, coalesce_listing_observations, composite_for_exch_code,
    composite_for_mic, effective_flag_as_of, exch_code_level, mic_for_exch_code, promote,
    AliasLineage, AliasNamespace, AliasObservation, EntityKey, EntityProfile, ExchCodeLevel,
    ExchangeToken, FigiExchCode, FigiFamily, Generation, GleifParentLink, GleifParentLinks,
    GleifRegistrationStatus, IdentifierKind, IdentityFuture, IdentityLookup, IdentityResolution,
    IdentityResolutionPort, IndependenceKnowledge, InstrumentRecord, ListingObservation,
    LookupHint, MemoryRosettaStore, NegativeReason, ParentReportingException, ResolutionEvidence,
    ResolutionObservation, ResolvedIdentity, RevalidationSubject, RosettaDelta, RosettaIndex,
    RosettaSnapshot, RosettaStore, RosettaWriteBatch, RosettaWriteOp, ScreeningOutcome,
    ScreeningRecord, ScreeningSubject, SharedRosettaIndex, StaleItem, StoredAlias, SymbolClass,
    TickerAlias, UnavailableReason, MAX_APPLY_BATCH_OPS, OPENSANCTIONS_ATTRIBUTION,
};

/// Stable identifier of this layer, surfaced by the desktop boot health stub.
pub const CRATE_ID: &str = "sentinel-core";

#[cfg(test)]
mod reexport_tests {
    use crate as sentinel_core;
    // Every SPEC-0011 §4.4.11 name must resolve as `sentinel_core::<Name>`.
    #[allow(unused_imports)]
    use sentinel_core::{
        macro_pit_arrow_schema, ohlcv_arrow_schema, orderbook_delta_arrow_schema,
        orderbook_snapshot_arrow_schema, parquet_partition_path, perp_stats_arrow_schema,
        quote_snapshot_arrow_schema, stream_book_delta_arrow_schema,
        stream_book_snapshot_arrow_schema, stream_partition_path, stream_perp_stats_arrow_schema,
        stream_status_arrow_schema, stream_trade_arrow_schema, trade_tick_arrow_schema,
        AnalyticalBatch, AssetClass, BookLevel, BookSide, DataHubPublisher, DataHubSink,
        DataHubSubscriber, DataHubTopic, FreshnessBadge, FreshnessPolicy, FundingRate,
        InstrumentKey, MarketId, MarketTickEnvelope, MarketTickPayload, NewsChannel,
        OrderBookDelta, OrderBookSnapshot, PerpStatsUpdate, QuoteSnapshot, SinkPublisher,
        StreamDataset, StreamState, StreamStatusUpdate, SubscriptionId, TopicPolicy, TradeSide,
        TradeTick, VenueInstrumentKey, VenueSymbol, ARROW_ONLY_ROW_THRESHOLD,
    };

    #[test]
    fn crate_root_reexports_resolve() {
        assert_eq!(ARROW_ONLY_ROW_THRESHOLD, 1_000);
        assert_eq!(
            stream_trade_arrow_schema().fields().len(),
            trade_tick_arrow_schema().fields().len() + 1
        );
        assert_eq!(
            FreshnessPolicy::STREAMING.live_max,
            FreshnessBadge::LIVE_MAX
        );
        assert_eq!(StreamDataset::ALL.len(), 4);
        assert_eq!(sentinel_core::command_status::PROMOTIONS.len(), 199);
    }
}
