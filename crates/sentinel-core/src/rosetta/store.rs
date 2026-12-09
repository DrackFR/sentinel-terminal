//! Persistence port contracts and write-batch operations (SPEC-0025 §4.1.11).

use std::future::Future;

use jiff::Timestamp;

use crate::entity::{Figi, Lei};
use crate::error::CoreError;
use crate::provider::ProviderId;
use crate::rosetta::alias::{AliasLineage, AliasNamespace, TickerAlias};
use crate::rosetta::evidence::ResolutionEvidence;
use crate::rosetta::gleif::GleifParentLinks;
use crate::rosetta::lookup::{EntityProfile, InstrumentRecord};
use crate::rosetta::sanctions::{ScreeningRecord, ScreeningSubject};

/// Maximum number of [`RosettaWriteOp`]s permitted in a single [`RosettaStore::apply`]
/// transaction (SPEC-0003 A3 W5 / PR #68 / issue #90 erratum).
pub const MAX_APPLY_BATCH_OPS: usize = 5_000;

/// Monotonic persistence generation counter (incremented once per atomic `apply`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Default)]
pub struct Generation(pub u64);

/// Persisted alias version paired with its storage `version_id`.
#[derive(Debug, Clone, PartialEq)]
pub struct StoredAlias {
    pub version_id: i64,
    pub alias: TickerAlias,
}

/// Stable lineage key of a legal entity in the Entity Master.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct EntityKey(pub i64);

impl EntityKey {
    /// Deterministic positive 63-bit lineage key derived from a canonical identifier
    /// (`lei:<LEI>` or `opendata:<ID>`).
    #[must_use]
    pub fn from_canonical_id(kind: &str, value: &str) -> Self {
        const OFFSET: u64 = 0xcbf2_9ce4_8422_2325;
        const PRIME: u64 = 0x0000_0100_0000_01b3;
        let mut h = OFFSET;
        for b in kind.bytes().chain(*b":").chain(value.bytes()) {
            h ^= u64::from(b);
            h = h.wrapping_mul(PRIME);
        }
        let positive = (h & 0x7fff_ffff_ffff_ffff).max(1);
        #[allow(clippy::cast_possible_wrap)]
        Self(positive as i64)
    }
}

/// Point-in-time snapshot (or delta) of the Entity Master.
///
/// For a delta (`delta_since(g)`), contains every version row inserted OR superseded with
/// `generation > g` or `superseded_generation > g`.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct RosettaSnapshot {
    pub generation: Generation,
    pub instruments: Vec<InstrumentRecord>,
    pub aliases: Vec<StoredAlias>,
    pub entities: Vec<EntityProfile>,
    pub screenings: Vec<ScreeningRecord>,
}

/// Incremental delta carrying rows inserted or superseded after a prior generation.
pub type RosettaDelta = RosettaSnapshot;

/// Operational reason recorded in the negative cache.
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum NegativeReason {
    NotFound,
    Unscoped,
}

impl NegativeReason {
    /// Wire/storage representation.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::NotFound => "not_found",
            Self::Unscoped => "unscoped",
        }
    }

    /// Parses the wire/storage representation.
    pub fn from_wire_str(s: &str) -> Result<Self, CoreError> {
        match s {
            "not_found" => Ok(Self::NotFound),
            "unscoped" => Ok(Self::Unscoped),
            _ => Err(CoreError::identifier(
                "NegativeReason",
                "unknown negative-cache reason",
            )),
        }
    }
}

/// Operational subject tracked in `rosetta_revalidation` (never read by PIT queries).
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum RevalidationSubject {
    Instrument(Figi),
    AliasLineage(AliasLineage),
    Entity(EntityKey),
    Screening(ScreeningSubject),
}

impl RevalidationSubject {
    /// `(subject_kind, subject_key)` encoding matching `rosetta_revalidation`.
    #[must_use]
    pub fn to_wire_pair(&self) -> (&'static str, String) {
        match self {
            Self::Instrument(f) => ("instrument", f.as_str().to_owned()),
            Self::AliasLineage(l) => ("alias_lineage", l.0.to_string()),
            Self::Entity(k) => ("entity", k.0.to_string()),
            Self::Screening(ScreeningSubject::Lei(l)) => {
                ("screening", format!("lei:{}", l.as_str()))
            }
            Self::Screening(ScreeningSubject::OpenData(id)) => {
                ("screening", format!("opendata:{}", id.as_str()))
            }
        }
    }

    /// Parses `(subject_kind, subject_key)` from `rosetta_revalidation`.
    pub fn from_wire_pair(kind: &str, key: &str) -> Result<Self, CoreError> {
        match kind {
            "instrument" => Ok(Self::Instrument(Figi::parse(key)?)),
            "alias_lineage" => {
                let id = key.parse::<u64>().map_err(|_| {
                    CoreError::identifier("RevalidationSubject", "invalid alias lineage key")
                })?;
                Ok(Self::AliasLineage(AliasLineage(id)))
            }
            "entity" => {
                let id = key.parse::<i64>().map_err(|_| {
                    CoreError::identifier("RevalidationSubject", "invalid entity key")
                })?;
                Ok(Self::Entity(EntityKey(id)))
            }
            "screening" => {
                if let Some(lei) = key.strip_prefix("lei:") {
                    Ok(Self::Screening(ScreeningSubject::Lei(
                        crate::entity::Lei::parse(lei)?,
                    )))
                } else if let Some(od) = key.strip_prefix("opendata:") {
                    Ok(Self::Screening(ScreeningSubject::OpenData(
                        crate::entity::OpenDataId::parse(od)?,
                    )))
                } else {
                    Err(CoreError::identifier(
                        "RevalidationSubject",
                        "invalid screening subject key",
                    ))
                }
            }
            _ => Err(CoreError::identifier(
                "RevalidationSubject",
                "unknown revalidation subject kind",
            )),
        }
    }
}

/// Stale subject returned by [`RosettaStore::stale`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StaleItem {
    pub subject: RevalidationSubject,
    pub last_validated_at: Timestamp,
}

/// Input observation for [`crate::rosetta::RosettaIndex::plan_upsert`].
#[derive(Debug, Clone, PartialEq)]
pub struct AliasObservation {
    pub namespace: AliasNamespace,
    pub symbol: String,
    pub canonical_figi: Figi,
    pub valid_from: Timestamp,
    pub valid_to: Option<Timestamp>,
    pub evidence: ResolutionEvidence,
    pub confidence: Option<f32>,
    pub source: ProviderId,
}

/// High-level domain observation translated by core `plan_upsert` into pure D3 write ops.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq)]
pub enum ResolutionObservation {
    /// Instrument metadata and/or alias observations from OpenFIGI or listing history.
    InstrumentAndAliases {
        instrument: Option<InstrumentRecord>,
        aliases: Vec<AliasObservation>,
    },
    /// Legal-entity profile observation from GLEIF, OpenData or external identifier links.
    Entity(EntityProfile),
    /// Append-only GLEIF Level 2 parent links.
    ParentLinks { lei: Lei, links: GleifParentLinks },
    /// Append-only OpenSanctions screening record.
    Screening(ScreeningRecord),
    /// Operational negative-cache entry.
    Negative {
        namespace: AliasNamespace,
        symbol: String,
        reason: NegativeReason,
    },
    /// Operational revalidation touch (creates no domain version).
    TouchValidated(RevalidationSubject),
    /// Human confirmation (`confirm = true`) or rejection (`confirm = false`) of an alias lineage.
    HumanDecision {
        lineage: AliasLineage,
        confirm: bool,
    },
}

/// Append-only / close-and-open persistence operations (Rule D3, §4.1.11).
///
/// There is NO operation that rewrites an existing domain version's payload.
#[derive(Debug, Clone, PartialEq)]
pub enum RosettaWriteOp {
    /// First version of a new lineage. Fails if the lineage already has a current version.
    OpenAlias(TickerAlias),
    /// Close-and-open: sets `superseded_known_at = at` on `prior_version_id` (must currently
    /// be `NULL`, else rollback) and inserts `next` (same lineage, `next.known_at == at`).
    ReviseAlias {
        prior_version_id: i64,
        at: Timestamp,
        next: TickerAlias,
    },
    /// Inserts a new instrument version (`record.known_at == at`) and supersedes the current
    /// version of the same canonical FIGI at `at`, if one exists.
    PutInstrumentVersion {
        at: Timestamp,
        record: InstrumentRecord,
    },
    /// Inserts a new entity version (`profile.known_at == at`) and supersedes the current
    /// version of the same `EntityKey` at `at`, if one exists.
    PutEntityVersion {
        at: Timestamp,
        profile: EntityProfile,
    },
    /// Appends GLEIF Level 2 parent links (append-only history).
    AppendParentLinks { lei: Lei, links: GleifParentLinks },
    /// Appends a screening record (append-only history, no natural-person PII).
    AppendScreening(ScreeningRecord),
    /// Upserts an operational negative-cache entry.
    PutNegative {
        namespace: AliasNamespace,
        symbol: String,
        checked_at: Timestamp,
        reason: NegativeReason,
    },
    /// Upserts an operational `rosetta_revalidation` timestamp (creates no domain version).
    TouchValidated {
        subject: RevalidationSubject,
        at: Timestamp,
    },
}

/// Ordered sequence of persistence operations applied atomically in one transaction.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct RosettaWriteBatch(pub Vec<RosettaWriteOp>);

impl RosettaWriteBatch {
    /// Empty write batch.
    #[must_use]
    pub const fn new() -> Self {
        Self(Vec::new())
    }

    /// Number of operations in this batch.
    #[must_use]
    pub fn len(&self) -> usize {
        self.0.len()
    }

    /// Whether this batch contains no operations.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// Splits a plan into consecutive chunks each bounded by [`MAX_APPLY_BATCH_OPS`] (5,000).
    #[must_use]
    pub fn into_bounded_chunks(self) -> Vec<Self> {
        if self.0.is_empty() {
            return Vec::new();
        }
        if self.0.len() <= MAX_APPLY_BATCH_OPS {
            return vec![self];
        }
        let mut chunks = Vec::with_capacity(self.0.len().div_ceil(MAX_APPLY_BATCH_OPS));
        let mut iter = self.0.into_iter();
        loop {
            let chunk: Vec<RosettaWriteOp> = iter.by_ref().take(MAX_APPLY_BATCH_OPS).collect();
            if chunk.is_empty() {
                break;
            }
            chunks.push(Self(chunk));
        }
        chunks
    }
}

/// Single-writer persistence port implemented by `sentinel-storage::StateStore` and
/// `sentinel_core::rosetta::MemoryRosettaStore`.
pub trait RosettaStore: Send + Sync {
    type Error: std::error::Error + Send + Sync + 'static;

    /// Applies up to [`MAX_APPLY_BATCH_OPS`] operations in one atomic transaction,
    /// bumping `generation` exactly once and returning the new generation.
    fn apply(
        &self,
        batch: RosettaWriteBatch,
    ) -> impl Future<Output = Result<Generation, Self::Error>> + Send;

    /// Full point-in-time snapshot of every version row in the Entity Master.
    fn snapshot(&self) -> impl Future<Output = Result<RosettaSnapshot, Self::Error>> + Send;

    /// Every version row inserted OR superseded after generation `g`.
    fn delta_since(
        &self,
        g: Generation,
    ) -> impl Future<Output = Result<RosettaDelta, Self::Error>> + Send;

    /// Reads the operational negative cache for `(ns, symbol)` if `checked_at >= not_before`.
    fn negative(
        &self,
        ns: &AliasNamespace,
        symbol: &str,
        not_before: Timestamp,
    ) -> impl Future<Output = Result<Option<NegativeReason>, Self::Error>> + Send;

    /// Returns up to `limit` subjects from `rosetta_revalidation` with `last_validated_at < older_than`.
    fn stale(
        &self,
        older_than: Timestamp,
        limit: u32,
    ) -> impl Future<Output = Result<Vec<StaleItem>, Self::Error>> + Send;
}
