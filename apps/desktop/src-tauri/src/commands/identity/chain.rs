//! Desktop identity resolution chain (SPEC-0025 §4.5 + Amendment A1.5).
//!
//! Strictly read-only with respect to user state and SQLite: never mutates layout,
//! watchlist, undo stack or `StateStore`. Only overlays remote hits into the in-memory
//! index and caches misses in a bounded 256-entry 60 s LRU.

use std::collections::VecDeque;
use std::future::Future;
use std::pin::Pin;
use std::sync::{Arc, Mutex, OnceLock, PoisonError};
use std::time::Duration;

use jiff::Timestamp;
use sentinel_core::rosetta::{
    classify_exchange_token, composite_for_mic, AliasLineage, AliasNamespace, IdentityLookup,
    IdentityResolution, IdentityResolutionPort, LookupHint, ResolutionEvidence, ResolvedIdentity,
    RosettaIndex, RosettaSnapshot, SharedRosettaIndex, SymbolClass, TickerAlias,
};
use sentinel_core::{AssetClass, EntityResolver, Figi, ProviderId, ResolutionState};
use sentinel_storage::StorageError;
use tokio::sync::OnceCell;
use tokio::time::Instant;

use super::{
    checked, checked_opt, IdentityQueryDto, IdentityResolutionDto, ResolvedIdentityDto,
    IDENTITY_NAMESPACE, MAX_SYMBOL_LEN,
};
use crate::commands::identity::snapshot;
use crate::ipc_error::IpcError;
use crate::state::AppState;

/// Hard ceiling on waiting for the remote host resolution port (§4.5.2 step 4, P9).
pub const IDENTITY_REMOTE_TIMEOUT: Duration = Duration::from_millis(2_500);

const NEGATIVE_LRU_CAP: usize = 256;
const NEGATIVE_LRU_TTL: Duration = Duration::from_secs(60);

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
struct NegativeKey {
    symbol: String,
    exchange: Option<String>,
    asset_class: Option<String>,
}

#[derive(Debug, Default)]
struct NegativeLru {
    entries: VecDeque<(NegativeKey, Instant)>,
}

impl NegativeLru {
    fn contains_fresh(&mut self, key: &NegativeKey, now: Instant) -> bool {
        self.entries
            .retain(|(_, inserted)| now.saturating_duration_since(*inserted) < NEGATIVE_LRU_TTL);
        self.entries.iter().any(|(k, _)| k == key)
    }

    fn insert(&mut self, key: NegativeKey, now: Instant) {
        self.entries.retain(|(k, inserted)| {
            k != &key && now.saturating_duration_since(*inserted) < NEGATIVE_LRU_TTL
        });
        if self.entries.len() >= NEGATIVE_LRU_CAP {
            let _ = self.entries.pop_front();
        }
        self.entries.push_back((key, now));
    }
}

#[doc(hidden)]
pub type SnapshotFuture =
    Pin<Box<dyn Future<Output = Result<RosettaSnapshot, StorageError>> + Send>>;

#[doc(hidden)]
pub type SnapshotHook = Arc<dyn Fn() -> SnapshotFuture + Send + Sync>;

/// Shared desktop identity resolution state held on [`AppState`] (§4.5.1).
pub struct IdentityState {
    index: Arc<SharedRosettaIndex>,
    loaded: OnceCell<()>,
    last_refresh: Mutex<Option<Instant>>,
    remote: OnceLock<Arc<dyn IdentityResolutionPort>>,
    negative: Mutex<NegativeLru>,
    snapshot_hook: OnceLock<SnapshotHook>,
}

impl Default for IdentityState {
    fn default() -> Self {
        Self {
            index: Arc::new(SharedRosettaIndex::new(RosettaIndex::empty())),
            loaded: OnceCell::new(),
            last_refresh: Mutex::new(None),
            remote: OnceLock::new(),
            negative: Mutex::new(NegativeLru::default()),
            snapshot_hook: OnceLock::new(),
        }
    }
}

impl IdentityState {
    /// Returns the shared index as an [`EntityResolver`] trait object for `AppState.entity_resolver`.
    #[must_use]
    pub fn index(&self) -> Arc<dyn EntityResolver + Send + Sync> {
        Arc::clone(&self.index) as Arc<dyn EntityResolver + Send + Sync>
    }

    /// A1.5: true when `resolver` is this state's own index. Compares **data addresses**
    /// only (`std::ptr::addr_eq` on `Arc::as_ptr`), never vtable pointers.
    #[must_use]
    pub fn is_index(&self, resolver: &Arc<dyn EntityResolver + Send + Sync>) -> bool {
        std::ptr::addr_eq(Arc::as_ptr(resolver), Arc::as_ptr(&self.index))
    }

    pub(super) fn shared_index(&self) -> &Arc<SharedRosettaIndex> {
        &self.index
    }

    pub(super) fn replace_index(&self, next: RosettaIndex) {
        self.index.replace(next);
    }

    pub(super) fn is_loaded(&self) -> bool {
        self.loaded.initialized()
    }

    pub(super) fn snapshot_hook(&self) -> Option<&SnapshotHook> {
        self.snapshot_hook.get()
    }

    /// Test-only seam to inject a custom snapshot loader (e.g. simulating a transient `StorageError`).
    ///
    /// # Errors
    ///
    /// [`IpcError::InvalidArgument`] if called more than once.
    #[doc(hidden)]
    pub fn set_snapshot_hook(&self, hook: SnapshotHook) -> Result<(), IpcError> {
        self.snapshot_hook
            .set(hook)
            .map_err(|_| IpcError::invalid_argument("snapshot_hook", "already set"))
    }

    pub(super) fn mark_refreshed(&self, at: Instant) {
        let mut guard = self
            .last_refresh
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        *guard = Some(at);
    }

    pub(super) fn last_refresh_lock(
        &self,
    ) -> std::sync::LockResult<std::sync::MutexGuard<'_, Option<Instant>>> {
        self.last_refresh.lock()
    }

    fn is_negative(&self, key: &NegativeKey) -> bool {
        let mut lru = self.negative.lock().unwrap_or_else(PoisonError::into_inner);
        lru.contains_fresh(key, Instant::now())
    }

    fn record_negative(&self, key: NegativeKey) {
        let mut lru = self.negative.lock().unwrap_or_else(PoisonError::into_inner);
        lru.insert(key, Instant::now());
    }
}

/// Attaches the remote host [`IdentityResolutionPort`] exactly once (§4.5.1).
///
/// # Errors
///
/// [`IpcError::InvalidArgument`] if called a second time.
pub fn attach_identity_port(
    state: &AppState,
    port: Arc<dyn IdentityResolutionPort>,
) -> Result<(), IpcError> {
    state
        .identity
        .remote
        .set(port)
        .map_err(|_| IpcError::invalid_argument("port", "identity port already attached"))
}

fn parse_asset_class(raw: Option<&str>) -> Option<AssetClass> {
    match raw?.trim().to_ascii_uppercase().as_str() {
        "EQ" => Some(AssetClass::Eq),
        "ETF" => Some(AssetClass::Etf),
        "IDX" => Some(AssetClass::Idx),
        "CUR" => Some(AssetClass::Cur),
        "CMD" => Some(AssetClass::Cmd),
        "FUT" => Some(AssetClass::Fut),
        "BND" => Some(AssetClass::Bnd),
        "CC" => Some(AssetClass::Cc),
        "PERP" => Some(AssetClass::Perp),
        "OPT" => Some(AssetClass::Opt),
        "PM" => Some(AssetClass::Pm),
        "MAC" => Some(AssetClass::Mac),
        _ => None,
    }
}

fn dto_from_resolved(
    resolved: ResolvedIdentity,
    resolution: IdentityResolutionDto,
) -> ResolvedIdentityDto {
    ResolvedIdentityDto {
        figi: resolved.family.canonical.as_str().to_owned(),
        symbol_display: resolved.symbol_display,
        exchange: resolved.exchange.map(|m| m.as_str().to_owned()),
        asset_class: resolved.asset_class.map(|c| c.code().to_owned()),
        resolution,
        lei: resolved.issuer_lei.map(|l| l.as_str().to_owned()),
        open_data_id: resolved
            .issuer_open_data_id
            .map(|id| id.as_str().to_owned()),
    }
}

fn aliases_from_remote_hit(
    lookup: &IdentityLookup,
    resolved: &ResolvedIdentity,
) -> Vec<TickerAlias> {
    let Ok(src) = ProviderId::new("rosetta_remote") else {
        return Vec::new();
    };
    let mut namespaces = lookup.candidate_namespaces();
    if namespaces.is_empty() {
        if let Some(mic) = &resolved.exchange {
            match lookup.classify_symbol() {
                SymbolClass::Ticker => {
                    namespaces.push(AliasNamespace::ExchangeTicker(mic.clone()));
                    if let Some(comp) = composite_for_mic(mic) {
                        namespaces.push(AliasNamespace::FigiExchCode(comp));
                    }
                }
                SymbolClass::Isin => {
                    if let Some(comp) = composite_for_mic(mic) {
                        namespaces.push(AliasNamespace::Isin(comp));
                    }
                }
                SymbolClass::Cusip => {
                    if let Some(comp) = composite_for_mic(mic) {
                        namespaces.push(AliasNamespace::Cusip(comp));
                    }
                }
                SymbolClass::Sedol => {
                    if let Some(comp) = composite_for_mic(mic) {
                        namespaces.push(AliasNamespace::Sedol(comp));
                    }
                }
                SymbolClass::Figi => {
                    namespaces.push(AliasNamespace::FigiAlias);
                }
            }
        }
    }

    let mut out = Vec::new();
    for ns in namespaces {
        let lineage = AliasLineage::compute(
            &ns,
            &lookup.symbol,
            &resolved.family.canonical,
            resolved.known_at,
        );
        let alias = TickerAlias {
            lineage,
            namespace: ns,
            symbol: lookup.symbol.clone(),
            canonical_figi: resolved.family.canonical.clone(),
            valid_from: resolved.known_at,
            valid_to: None,
            known_at: resolved.known_at,
            superseded_known_at: None,
            state: ResolutionState::DeterministicVerified,
            evidence: resolved.evidence.clone(),
            confidence: None,
            source: src.clone(),
        };
        if alias.validate().is_ok() {
            out.push(alias);
        }
    }
    if let Some(exch_figi) = &resolved.family.exchange_level {
        if exch_figi != &resolved.family.canonical {
            let sym = exch_figi.as_str().to_owned();
            let lineage = AliasLineage::compute(
                &AliasNamespace::FigiAlias,
                &sym,
                &resolved.family.canonical,
                resolved.known_at,
            );
            let alias = TickerAlias {
                lineage,
                namespace: AliasNamespace::FigiAlias,
                symbol: sym,
                canonical_figi: resolved.family.canonical.clone(),
                valid_from: resolved.known_at,
                valid_to: None,
                known_at: resolved.known_at,
                superseded_known_at: None,
                state: ResolutionState::DeterministicVerified,
                evidence: resolved.evidence.clone(),
                confidence: None,
                source: src,
            };
            if alias.validate().is_ok() {
                out.push(alias);
            }
        }
    }
    out
}

/// Home listing of a bare ticker typed without an exchange: a B3-shaped ticker
/// (`PETR4`, `VALE3`, `TAEE11`) lists on B3, a plain letter ticker (`AAPL`, `BRK.B`) on the
/// US composite. `None` for anything else (FIGIs, ISINs, crypto pairs, typed qualifiers).
#[must_use]
pub fn home_exchange(symbol: &str, asset_class: Option<&str>) -> Option<&'static str> {
    if let Some(ac) = asset_class {
        if !matches!(ac.trim().to_ascii_uppercase().as_str(), "EQ" | "ETF") {
            return None;
        }
    }
    let s = symbol.trim().to_ascii_uppercase();
    let bytes = s.as_bytes();
    let letters = bytes.iter().take_while(|b| b.is_ascii_uppercase()).count();
    let digits = &bytes[letters..];
    if letters == 4 && (1..=2).contains(&digits.len()) && digits.iter().all(u8::is_ascii_digit) {
        return Some("B3");
    }
    let us_shape = (1..=5).contains(&letters)
        && (digits.is_empty()
            || (digits.len() == 2 && digits[0] == b'.' && digits[1].is_ascii_uppercase()));
    us_shape.then_some("US")
}

/// Resolution chain of SPEC-0025 §4.5.2 (including A1.5 step 3b), then — for a bare ticker
/// typed without an exchange that did not resolve uniquely — the same chain scoped to its
/// home listing ([`home_exchange`]), so `PETR4 G` charts PETR4 on B3 and `AAPL G` the US line.
///
/// Read-only on storage and user state; never logs typed text or identifiers (Rule S5).
pub async fn resolve(
    state: &AppState,
    query: &IdentityQueryDto,
) -> Result<Option<ResolvedIdentityDto>, IpcError> {
    let first = resolve_once(state, query).await?;
    if first.is_some()
        || query
            .exchange
            .as_deref()
            .is_some_and(|e| !e.trim().is_empty())
    {
        return Ok(first);
    }
    let Some(home) = home_exchange(&query.symbol, query.asset_class.as_deref()) else {
        return Ok(first);
    };
    let scoped = IdentityQueryDto {
        symbol: query.symbol.clone(),
        exchange: Some(home.to_owned()),
        asset_class: query.asset_class.clone(),
    };
    resolve_once(state, &scoped).await
}

async fn resolve_once(
    state: &AppState,
    query: &IdentityQueryDto,
) -> Result<Option<ResolvedIdentityDto>, IpcError> {
    let symbol = checked("symbol", &query.symbol, MAX_SYMBOL_LEN)?;
    let exchange_trimmed = checked_opt("exchange", query.exchange.as_deref())?;
    let asset_class_trimmed = checked_opt("assetClass", query.asset_class.as_deref())?;

    // Step 1: Lazy local snapshot load (awaited BEFORE FIGI canonicalization!).
    // Errors keep `loaded` unset so the next call retries, and are never surfaced.
    let _ = state
        .identity
        .loaded
        .get_or_try_init(|| snapshot::load_initial(state))
        .await;
    snapshot::maybe_spawn_background_refresh(state);

    let upper = symbol.to_ascii_uppercase();
    let exchange_token = exchange_trimmed.as_deref().map(classify_exchange_token);
    let parsed_asset_class = parse_asset_class(asset_class_trimmed.as_deref());
    let now = Timestamp::now();
    let neg_key = NegativeKey {
        symbol: upper.clone(),
        exchange: exchange_trimmed.clone(),
        asset_class: asset_class_trimmed.clone(),
    };

    // Step 2: Canonical FIGI input.
    if let Ok(figi) = Figi::parse(&upper) {
        let lookup = IdentityLookup {
            symbol: figi.as_str().to_owned(),
            namespace_hint: LookupHint::User { exchange: None },
            asset_class: parsed_asset_class,
            as_of: now,
        };
        if let IdentityResolution::Resolved(resolved) = state.identity.index.load().resolve(&lookup)
        {
            if resolved.evidence != ResolutionEvidence::CanonicalInput {
                tracing::debug!(
                    target: "sentinel::ipc",
                    step = "figi_local",
                    outcome = "deterministic_verified",
                    "identity resolved"
                );
                return Ok(Some(dto_from_resolved(
                    resolved,
                    IdentityResolutionDto::DeterministicVerified,
                )));
            }
        }
        // Unknown in local master -> try Step 4 remote port if attached and not negative-cached
        if let Some(dto) = try_remote(state, &lookup, &neg_key).await {
            return Ok(Some(dto));
        }
        // Fallback: return unchanged FIGI with canonical_input, assetClass: null (A1.5)
        tracing::debug!(
            target: "sentinel::ipc",
            step = "figi_fallback",
            outcome = "canonical_input",
            "identity resolved"
        );
        return Ok(Some(ResolvedIdentityDto {
            figi: figi.as_str().to_owned(),
            symbol_display: symbol.to_owned(),
            exchange: exchange_trimmed,
            asset_class: None,
            resolution: IdentityResolutionDto::CanonicalInput,
            lei: None,
            open_data_id: None,
        }));
    }

    let Ok(lookup) = IdentityLookup::new(
        &upper,
        LookupHint::User {
            exchange: exchange_token,
        },
        parsed_asset_class,
        now,
    ) else {
        return Ok(None);
    };

    // Step 3: Local Entity Master (non-FIGI input).
    // Note: ExchangeToken::Unknown yields NotFound in step 3 and skips step 4 (zero remote calls).
    let local = state.identity.index.load().resolve(&lookup);
    match local {
        IdentityResolution::Resolved(resolved) => {
            tracing::debug!(
                target: "sentinel::ipc",
                step = "local_master",
                outcome = "deterministic_verified",
                "identity resolved"
            );
            return Ok(Some(dto_from_resolved(
                resolved,
                IdentityResolutionDto::DeterministicVerified,
            )));
        }
        IdentityResolution::Ambiguous { .. } => {
            // Skip step 3b on Ambiguous (A1.5: injected resolver must not pick a listing the master refused to guess).
            tracing::debug!(
                target: "sentinel::ipc",
                step = "local_master",
                outcome = "ambiguous",
                "identity ambiguous locally"
            );
        }
        IdentityResolution::NotFound => {
            // Step 3b (A1.5): Injected custom resolver seam (skipped when slot is identity's own index).
            if let Some(resolver) = state.entity_resolver.clone() {
                if !state.identity.is_index(&resolver) {
                    let namespace = ProviderId::new(IDENTITY_NAMESPACE)
                        .map_err(|_| IpcError::internal("identity_namespace"))?;
                    let sym_key = upper.clone();
                    let mapping = tokio::task::spawn_blocking(move || {
                        resolver.resolve_vendor_ticker(&namespace, &sym_key)
                    })
                    .await
                    .map_err(|_| IpcError::internal("identity_resolver_task"))?
                    .map_err(|_| IpcError::internal("identity_resolver"))?;
                    if let Some(m) = mapping.filter(sentinel_core::VendorTickerMapping::is_trusted)
                    {
                        tracing::debug!(
                            target: "sentinel::ipc",
                            step = "injected_resolver",
                            outcome = "deterministic_verified",
                            "identity resolved"
                        );
                        return Ok(Some(ResolvedIdentityDto {
                            figi: m.figi.as_str().to_owned(),
                            symbol_display: symbol.to_owned(),
                            exchange: exchange_trimmed,
                            asset_class: None,
                            resolution: IdentityResolutionDto::DeterministicVerified,
                            lei: None,
                            open_data_id: None,
                        }));
                    }
                }
            }
        }
        // A local index never reports `Unavailable`; nothing else to do before step 4.
        _ => {}
    }

    // Step 4: Remote port (if attached, exchange is not Unknown, and not in negative LRU).
    if !lookup.has_unknown_exchange() {
        if let Some(dto) = try_remote(state, &lookup, &neg_key).await {
            return Ok(Some(dto));
        }
    }

    // Step 5: Unresolved.
    tracing::debug!(
        target: "sentinel::ipc",
        step = "exhausted",
        outcome = "not_found",
        "identity unresolved"
    );
    Ok(None)
}

async fn try_remote(
    state: &AppState,
    lookup: &IdentityLookup,
    neg_key: &NegativeKey,
) -> Option<ResolvedIdentityDto> {
    let port = state.identity.remote.get()?;
    if state.identity.is_negative(neg_key) {
        tracing::debug!(
            target: "sentinel::ipc",
            step = "negative_lru",
            outcome = "not_found",
            "identity skipped via negative lru"
        );
        return None;
    }
    match tokio::time::timeout(IDENTITY_REMOTE_TIMEOUT, port.resolve(lookup)).await {
        Ok(IdentityResolution::Resolved(resolved)) => {
            let aliases = aliases_from_remote_hit(lookup, &resolved);
            let _ = state.identity.index.insert_resolved(&resolved, &aliases);
            tracing::debug!(
                target: "sentinel::ipc",
                step = "remote_port",
                outcome = "deterministic_verified",
                "identity resolved"
            );
            Some(dto_from_resolved(
                resolved,
                IdentityResolutionDto::DeterministicVerified,
            ))
        }
        Ok(IdentityResolution::NotFound) => {
            state.identity.record_negative(neg_key.clone());
            tracing::debug!(
                target: "sentinel::ipc",
                step = "remote_port",
                outcome = "not_found",
                "identity remote miss cached"
            );
            None
        }
        Ok(IdentityResolution::Ambiguous { .. }) => {
            tracing::debug!(
                target: "sentinel::ipc",
                step = "remote_port",
                outcome = "ambiguous",
                "identity remote ambiguous"
            );
            None
        }
        Ok(IdentityResolution::Unavailable { .. }) | Ok(_) => {
            tracing::debug!(
                target: "sentinel::ipc",
                step = "remote_port",
                outcome = "unavailable",
                "identity remote unavailable"
            );
            None
        }
        Err(_) => {
            tracing::warn!(
                target: "sentinel::ipc",
                step = "remote_port",
                outcome = "timeout",
                "identity remote port timed out"
            );
            None
        }
    }
}
