//! M1-R: SPEC-0025 Rosetta wiring (SPEC-0026 §4.4.2, compiled with
//! `sentinel_has_rosetta`).
//!
//! `RosettaHost` holds the single read-write `RosettaService<StateStore>` (CS-5
//! obligation 3), answers `identity.resolve` and the listing check through
//! `RosettaService::resolve` (obligation 6), and runs the bounded maintenance task
//! (obligation 4: at most one tick per `rosetta_maintenance_interval_ms` ≥ 10 s, budget
//! ≤ 1 000 jobs), pushing `RosettaDeltaAvailable` when the generation advances.
//!
//! **Re-keying (rebuild-and-swap, binding).** On `vault.unlock`, `vault.lock` and a put or
//! delete of the `openfigi` / `opensanctions` key, under `rekey`: (1) stop the maintenance
//! task and await it; (2) take every `in_flight` permit, so running calls finish on the old
//! service; (3) read the keys only when the vault is unlocked; (4) rebuild the gateways
//! (keyed OpenFIGI 25/6 s with a key, keyless 25/60 s without) and the config; (5) open a
//! new service, which reloads the snapshot from SQLite; (6) swap the `Arc` under a short
//! write guard; (7) release the permits and restart maintenance. A failed open keeps the old
//! instance, except after `vault.lock`, where no keyed instance may stay: the host then
//! answers `Unavailable` until a keyless rebuild succeeds.
//!
//! Obligations 1 and 2 (gateways and `SecretString` keys) are covered by the rebuild.
//! Obligations 5 and 7 (vendor-batch resolution of live ticks, COTAHIST / EDGAR / CVM
//! identifier feeds) have no producer in M1: M1 publishes no tick, and COTAHIST, EDGAR and
//! CVM are not routed. Each M1 job instead resolves its vendor symbol with a one-entry
//! resolver built from the listing this service verified (`identity::JobResolver`).

use std::sync::{Arc, Mutex, PoisonError, RwLock};
use std::time::Duration;

use jiff::Timestamp;
use sentinel_core::rosetta::{
    classify_exchange_token, IdentifierKind, IdentityLookup, IdentityResolution, LookupHint,
    ResolutionEvidence, ResolvedIdentity, UnavailableReason,
};
use sentinel_core::shp1::{
    FigiFamilyDto, HostEvent, IdentityLookupDto, IdentityResolutionDto, LookupHintDto,
    ProviderHealthState, ResolutionEvidenceDto, ResolvedIdentityMirrorDto, UnavailableReasonDto,
};
use sentinel_core::ProviderId;
use sentinel_providers::http::HttpTransport;
use sentinel_providers::rosetta::{OpenFigiConfig, RosettaConfig, RosettaGateways, RosettaService};
use sentinel_providers::{HttpGateway, ProviderRegistry, SecretString};
use sentinel_storage::StateStore;
use tokio::sync::{watch, Semaphore};

use crate::clock::{rfc3339, HostClock, ProviderClock};
use crate::config::HostConfig;
use crate::events::Events;
use crate::identity::{BoxFuture, HostIdentity};
use crate::vault::VaultHost;

const MAX_PERMITS: u32 = 1_024;
/// Provider ids whose key change re-keys Rosetta.
pub const ROSETTA_KEY_PROVIDERS: [&str; 2] = ["openfigi", "opensanctions"];

type Service = RosettaService<StateStore>;

struct Maintenance {
    stop: watch::Sender<bool>,
    task: tokio::task::JoinHandle<()>,
}

/// The host's Rosetta holder.
pub struct RosettaHost {
    service: RwLock<Option<Arc<Service>>>,
    in_flight: Arc<Semaphore>,
    rekey: tokio::sync::Mutex<()>,
    maintenance: Mutex<Option<Maintenance>>,
    state: StateStore,
    registry: Arc<ProviderRegistry>,
    transport: Arc<dyn HttpTransport>,
    vault: Arc<VaultHost>,
    config: HostConfig,
    clock: Arc<dyn HostClock>,
    events: Arc<Events>,
}

fn pid(id: &str) -> Option<ProviderId> {
    ProviderId::new(id).ok()
}

impl RosettaHost {
    /// Opens the first (always keyless: the vault is locked at boot) service.
    ///
    /// # Errors
    /// A static description when the service cannot be opened.
    pub async fn open(
        state: StateStore,
        registry: Arc<ProviderRegistry>,
        transport: Arc<dyn HttpTransport>,
        vault: Arc<VaultHost>,
        config: HostConfig,
        clock: Arc<dyn HostClock>,
        events: Arc<Events>,
    ) -> Result<Arc<Self>, &'static str> {
        let host = Arc::new(Self {
            service: RwLock::new(None),
            in_flight: Arc::new(Semaphore::new(MAX_PERMITS as usize)),
            rekey: tokio::sync::Mutex::new(()),
            maintenance: Mutex::new(None),
            state,
            registry,
            transport,
            vault,
            config,
            clock,
            events,
        });
        let service = host.build(None, None).await?;
        *host.service.write().unwrap_or_else(PoisonError::into_inner) = Some(Arc::new(service));
        host.spawn_maintenance();
        Ok(host)
    }

    fn gateways(
        &self,
        openfigi_key: Option<&SecretString>,
    ) -> Result<RosettaGateways, &'static str> {
        let id = |s| pid(s).ok_or("rosetta provider id");
        let openfigi_id = id("openfigi")?;
        let limiter = OpenFigiConfig {
            api_key: openfigi_key.cloned(),
        }
        .rate_limiter()
        .map_err(|_| "openfigi limiter")?;
        let mut openfigi =
            HttpGateway::with_transport(Arc::clone(&self.transport), limiter).with_single_flight();
        if let Some(breaker) = self.registry.breaker(&openfigi_id) {
            openfigi = openfigi.with_breaker(breaker);
        }
        let gleif = self
            .registry
            .gateway(&id("gleif")?, Arc::clone(&self.transport))
            .map_err(|_| "gleif gateway")?;
        let opensanctions = self
            .registry
            .gateway(&id("opensanctions")?, Arc::clone(&self.transport))
            .map_err(|_| "opensanctions gateway")?;
        Ok(RosettaGateways {
            openfigi,
            gleif,
            opensanctions,
        })
    }

    async fn build(
        &self,
        openfigi_key: Option<SecretString>,
        opensanctions_key: Option<SecretString>,
    ) -> Result<Service, &'static str> {
        let gateways = self.gateways(openfigi_key.as_ref())?;
        let cfg = RosettaConfig {
            openfigi_key,
            opensanctions_key,
            sanctions_enabled: self.config.rosetta_sanctions_enabled,
            ..RosettaConfig::default()
        };
        RosettaService::open(
            self.state.clone(),
            gateways,
            None,
            cfg,
            Arc::new(ProviderClock(Arc::clone(&self.clock))),
        )
        .await
        .map_err(|_| "rosetta service open failed")
    }

    fn current(&self) -> Option<Arc<Service>> {
        self.service
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    fn spawn_maintenance(self: &Arc<Self>) {
        let Some(service) = self.current() else {
            return;
        };
        let (stop, mut stopped) = watch::channel(false);
        let period = Duration::from_millis(u64::from(
            self.config.rosetta_maintenance_interval_ms.max(10_000),
        ));
        let budget = self.config.rosetta_maintenance_budget_jobs.clamp(1, 1_000);
        let (events, clock) = (Arc::clone(&self.events), Arc::clone(&self.clock));
        let task = tokio::spawn(async move {
            let mut last = service.index().load().generation().0;
            loop {
                tokio::select! {
                    () = tokio::time::sleep(period) => {}
                    _ = stopped.wait_for(|s| *s) => break,
                }
                // The stop signal is checked only between ticks: a running tick commits.
                if service.maintenance_tick(budget).await.is_err() {
                    tracing::warn!("rosetta maintenance tick failed");
                }
                let generation = service.index().load().generation().0;
                if generation > last {
                    last = generation;
                    events.push(HostEvent::RosettaDeltaAvailable {
                        generation,
                        observed_at: rfc3339(clock.now()),
                    });
                }
            }
        });
        *self
            .maintenance
            .lock()
            .unwrap_or_else(PoisonError::into_inner) = Some(Maintenance { stop, task });
    }

    async fn stop_maintenance(&self) {
        let running = self
            .maintenance
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take();
        if let Some(m) = running {
            m.stop.send_replace(true);
            let _ = m.task.await;
        }
    }

    /// Rebuild-and-swap after a vault state or key change. `after_lock` marks a
    /// `vault.lock` trigger (no keyed instance may survive it).
    pub async fn rekey(self: &Arc<Self>, after_lock: bool) {
        let _serial = self.rekey.lock().await;
        self.stop_maintenance().await;
        let Ok(all) = self.in_flight.acquire_many(MAX_PERMITS).await else {
            return;
        };
        let (openfigi_key, opensanctions_key) = if self.vault.is_unlocked() {
            let read = |id: &'static str| async move {
                let provider = pid(id)?;
                self.vault
                    .get_secret_internal(&provider, "api_key")
                    .await
                    .ok()
                    .flatten()
                    .map(|k| SecretString::new(k.expose_secret()))
            };
            (read("openfigi").await, read("opensanctions").await)
        } else {
            (None, None)
        };
        match self.build(openfigi_key, opensanctions_key).await {
            Ok(service) => {
                *self.service.write().unwrap_or_else(PoisonError::into_inner) =
                    Some(Arc::new(service));
            }
            Err(reason) => {
                tracing::error!(reason, "rosetta rebuild failed");
                if after_lock {
                    // Never keep a keyed instance after vault.lock.
                    *self.service.write().unwrap_or_else(PoisonError::into_inner) = None;
                }
                self.events.set_health(
                    "openfigi",
                    ProviderHealthState::Degraded,
                    Some("rosetta_rebuild_failed"),
                );
            }
        }
        drop(all);
        self.spawn_maintenance();
    }

    /// Stops the maintenance task (shutdown).
    pub async fn shutdown(&self) {
        self.stop_maintenance().await;
    }
}

impl HostIdentity for RosettaHost {
    fn resolve<'a>(
        &'a self,
        lookup: &'a IdentityLookupDto,
    ) -> BoxFuture<'a, IdentityResolutionDto> {
        Box::pin(async move {
            let Some(lookup) = to_lookup(lookup) else {
                return IdentityResolutionDto::NotFound;
            };
            let Ok(_permit) = Arc::clone(&self.in_flight).acquire_owned().await else {
                return IdentityResolutionDto::Unavailable {
                    reason: UnavailableReasonDto::Upstream,
                };
            };
            let Some(service) = self.current() else {
                return IdentityResolutionDto::Unavailable {
                    reason: UnavailableReasonDto::Upstream,
                };
            };
            to_dto(service.resolve(&lookup).await)
        })
    }
}

/// `IdentityLookupDto` → SPEC-0025 `IdentityLookup` (the exchange token classified by
/// SPEC-0025 §4.1.4). `None` when the symbol or `as_of` is invalid.
fn to_lookup(dto: &IdentityLookupDto) -> Option<IdentityLookup> {
    let hint = match &dto.namespace_hint {
        LookupHintDto::User { exchange } => LookupHint::User {
            exchange: exchange.as_deref().map(classify_exchange_token),
        },
        LookupHintDto::Vendor { provider_id } => LookupHint::Vendor(pid(provider_id)?),
    };
    let as_of: Timestamp = dto.as_of.parse().ok()?;
    IdentityLookup::new(&dto.symbol, hint, dto.asset_class, as_of).ok()
}

fn evidence_dto(evidence: &ResolutionEvidence) -> ResolutionEvidenceDto {
    let kind = |k: &IdentifierKind| k.as_id_type().to_owned();
    match evidence {
        ResolutionEvidence::CanonicalInput => ResolutionEvidenceDto::CanonicalInput,
        ResolutionEvidence::ExactIdentifier { id_type } => ResolutionEvidenceDto::ExactIdentifier {
            id_type: kind(id_type),
        },
        ResolutionEvidence::TickerExchangeUnique => ResolutionEvidenceDto::TickerExchangeUnique,
        ResolutionEvidence::TickerGlobalUnique => ResolutionEvidenceDto::TickerGlobalUnique,
        ResolutionEvidence::VendorRule { provider } => ResolutionEvidenceDto::VendorRule {
            provider: provider.as_str().to_owned(),
        },
        ResolutionEvidence::GleifIsinMapping => ResolutionEvidenceDto::GleifIsinMapping,
        ResolutionEvidence::GleifRegisteredAs => ResolutionEvidenceDto::GleifRegisteredAs,
        ResolutionEvidence::OpenDataCrossReference { via } => {
            ResolutionEvidenceDto::OpenDataCrossReference { via: kind(via) }
        }
        ResolutionEvidence::HumanConfirmed => ResolutionEvidenceDto::HumanConfirmed,
        ResolutionEvidence::AmbiguousCandidates { n } => {
            ResolutionEvidenceDto::AmbiguousCandidates { n: *n }
        }
        ResolutionEvidence::FuzzyName { score_milli } => ResolutionEvidenceDto::FuzzyName {
            score_milli: *score_milli,
        },
        // A newer, unknown evidence kind is never reported as deterministic.
        _ => ResolutionEvidenceDto::ConflictDetected,
    }
}

fn resolved_dto(r: &ResolvedIdentity) -> ResolvedIdentityMirrorDto {
    let figi = |f: &sentinel_core::Figi| f.as_str().to_owned();
    ResolvedIdentityMirrorDto {
        family: FigiFamilyDto {
            canonical: figi(&r.family.canonical),
            exchange_level: r.family.exchange_level.as_ref().map(figi),
            composite: r.family.composite.as_ref().map(figi),
            share_class: r.family.share_class.as_ref().map(figi),
        },
        symbol_display: r.symbol_display.clone(),
        exchange: r.exchange.as_ref().map(|m| m.as_str().to_owned()),
        asset_class: r.asset_class,
        issuer_lei: r.issuer_lei.as_ref().map(|l| l.as_str().to_owned()),
        issuer_open_data_id: r
            .issuer_open_data_id
            .as_ref()
            .map(|o| o.as_str().to_owned()),
        evidence: evidence_dto(&r.evidence),
        known_at: rfc3339(r.known_at),
    }
}

/// SPEC-0025 `IdentityResolution` → its `shp1` mirror (lossless).
pub fn to_dto(resolution: IdentityResolution) -> IdentityResolutionDto {
    match resolution {
        IdentityResolution::Resolved(r) => {
            IdentityResolutionDto::Resolved(Box::new(resolved_dto(&r)))
        }
        IdentityResolution::Ambiguous { candidates } => {
            IdentityResolutionDto::Ambiguous { candidates }
        }
        IdentityResolution::Unavailable { reason } => IdentityResolutionDto::Unavailable {
            reason: match reason {
                UnavailableReason::RateLimited => UnavailableReasonDto::RateLimited,
                UnavailableReason::Timeout => UnavailableReasonDto::Timeout,
                UnavailableReason::MissingCredential => UnavailableReasonDto::MissingCredential,
                _ => UnavailableReasonDto::Upstream,
            },
        },
        // NotFound, and any newer outcome: no identity (fail closed, never fetched).
        _ => IdentityResolutionDto::NotFound,
    }
}
