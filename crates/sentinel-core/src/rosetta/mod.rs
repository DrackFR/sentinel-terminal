//! Entity resolution ("Rosetta Stone") pure domain model, point-in-time index,
//! persistence contracts and remote port (SPEC-0025 §4.1).
//!
//! Pure `std` + existing core dependencies only: zero I/O, zero HTTP/DB types.

pub mod alias;
pub mod evidence;
pub mod exchange;
pub mod family;
pub mod gleif;
pub mod history;
pub mod index;
pub mod lookup;
pub mod memory;
#[cfg(test)]
mod perf;
pub mod port;
pub mod sanctions;
pub mod store;

pub use alias::{normalize_alias_symbol, AliasLineage, AliasNamespace, TickerAlias};
pub use evidence::{promote, IdentifierKind, ResolutionEvidence};
pub use exchange::{
    classify_exchange_token, composite_for_exch_code, composite_for_mic, exch_code_level,
    is_composite_exch_code, local_exch_codes_for_mic, mic_for_exch_code, ExchCodeLevel,
    ExchangeToken, FigiExchCode, COMPOSITE_EXCH_CODES, KNOWN_MICS, LOCAL_EXCH_CODES,
};
pub use family::FigiFamily;
pub use gleif::{
    GleifParentLink, GleifParentLinks, GleifRegistrationStatus, IndependenceKnowledge,
    ParentReportingException,
};
pub use history::{coalesce_listing_observations, ListingObservation};
pub use index::{RosettaIndex, SharedRosettaIndex};
pub use lookup::{
    EntityProfile, IdentityLookup, IdentityResolution, InstrumentRecord, LookupHint,
    ResolvedIdentity, SymbolClass, UnavailableReason,
};
pub use memory::MemoryRosettaStore;
pub use port::{IdentityFuture, IdentityResolutionPort};
pub use sanctions::{
    effective_flag_as_of, ScreeningOutcome, ScreeningRecord, ScreeningSubject,
    OPENSANCTIONS_ATTRIBUTION,
};
pub use store::{
    AliasObservation, EntityKey, Generation, NegativeReason, ResolutionObservation,
    RevalidationSubject, RosettaDelta, RosettaSnapshot, RosettaStore, RosettaWriteBatch,
    RosettaWriteOp, StaleItem, StoredAlias, MAX_APPLY_BATCH_OPS,
};
