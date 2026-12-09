//! SPEC-0006 A4.2.4: the desktop `IdentityResolutionPort` over the `SHP1` `identity.resolve`
//! op (SPEC-0025 CS-5 desktop side, §4.6 item 8).
//!
//! - 2.5 s timeout (SPEC-0025 §4.5.2). No host, a timeout, a host error or a reply that does
//!   not convert gives `IdentityResolution::Unavailable`; the port never fabricates an
//!   identity (D1).
//! - The port holds a [`HostHandle`], which always uses the current connection, so one port
//!   follows every host restart. It is attached with `attach_identity_port` exactly once,
//!   after the first successful handshake ([`install_on_first_ready`]).

use std::sync::Arc;

use sentinel_core::rosetta::port::{IdentityFuture, IdentityResolutionPort};
use sentinel_core::rosetta::{
    ExchangeToken, FigiFamily, IdentifierKind, IdentityLookup, IdentityResolution, LookupHint,
    ResolutionEvidence, ResolvedIdentity, UnavailableReason,
};
use sentinel_core::shp1::{
    ControlOp, FigiFamilyDto, IdentityLookupDto, IdentityResolutionDto, LookupHintDto,
    ResolutionEvidenceDto, ResolvedIdentityMirrorDto, UnavailableReasonDto,
};
use sentinel_core::{ExchangeMic, Figi, Lei, OpenDataId, ProviderId};

use super::HostHandle;
use crate::commands::identity::IDENTITY_REMOTE_TIMEOUT;

/// The host-backed identity port.
#[derive(Debug, Clone)]
pub struct HostIdentityPort {
    host: HostHandle,
}

impl HostIdentityPort {
    /// A port over `host` (follows its restarts).
    #[must_use]
    pub fn new(host: HostHandle) -> Self {
        Self { host }
    }
}

/// Calls `attach` with one port over `host` after the host's first successful handshake,
/// exactly once for the life of `host`.
pub fn install_on_first_ready<F>(host: &HostHandle, attach: F)
where
    F: FnOnce(Arc<dyn IdentityResolutionPort>) + Send + 'static,
{
    let port: Arc<dyn IdentityResolutionPort> = Arc::new(HostIdentityPort::new(host.clone()));
    host.set_on_first_ready(Box::new(move || attach(port)));
}

/// The wire lookup; `None` for an unrecognized exchange qualifier, which SPEC-0025 answers
/// `NotFound` with zero remote calls.
#[must_use]
pub fn lookup_to_dto(lookup: &IdentityLookup) -> Option<IdentityLookupDto> {
    let namespace_hint = match &lookup.namespace_hint {
        LookupHint::User { exchange: None } => LookupHintDto::User { exchange: None },
        LookupHint::User {
            exchange: Some(ExchangeToken::Mic(mic)),
        } => LookupHintDto::User {
            exchange: Some(mic.as_str().to_owned()),
        },
        LookupHint::User {
            exchange: Some(ExchangeToken::FigiExch(code)),
        } => LookupHintDto::User {
            exchange: Some(code.as_str().to_owned()),
        },
        LookupHint::User {
            exchange: Some(ExchangeToken::Unknown),
        } => return None,
        LookupHint::Vendor(provider) => LookupHintDto::Vendor {
            provider_id: provider.as_str().to_owned(),
        },
    };
    Some(IdentityLookupDto {
        symbol: lookup.symbol.clone(),
        namespace_hint,
        asset_class: lookup.asset_class,
        as_of: lookup.as_of.to_string(),
    })
}

fn reason(r: UnavailableReasonDto) -> UnavailableReason {
    match r {
        UnavailableReasonDto::RateLimited => UnavailableReason::RateLimited,
        UnavailableReasonDto::Timeout => UnavailableReason::Timeout,
        UnavailableReasonDto::MissingCredential => UnavailableReason::MissingCredential,
        UnavailableReasonDto::Upstream => UnavailableReason::Upstream,
    }
}

fn opt<T>(value: Option<&String>, parse: impl Fn(&str) -> Option<T>) -> Result<Option<T>, ()> {
    value.map(|v| parse(v).ok_or(())).transpose()
}

fn family(dto: &FigiFamilyDto) -> Result<FigiFamily, ()> {
    let figi = |s: &str| Figi::parse(s).ok();
    Ok(FigiFamily {
        canonical: Figi::parse(&dto.canonical).map_err(|_| ())?,
        exchange_level: opt(dto.exchange_level.as_ref(), figi)?,
        composite: opt(dto.composite.as_ref(), figi)?,
        share_class: opt(dto.share_class.as_ref(), figi)?,
    })
}

fn evidence(dto: &ResolutionEvidenceDto) -> Result<ResolutionEvidence, ()> {
    let kind = |s: &str| IdentifierKind::from_id_type(s).ok_or(());
    Ok(match dto {
        ResolutionEvidenceDto::CanonicalInput => ResolutionEvidence::CanonicalInput,
        ResolutionEvidenceDto::ExactIdentifier { id_type } => ResolutionEvidence::ExactIdentifier {
            id_type: kind(id_type)?,
        },
        ResolutionEvidenceDto::TickerExchangeUnique => ResolutionEvidence::TickerExchangeUnique,
        ResolutionEvidenceDto::TickerGlobalUnique => ResolutionEvidence::TickerGlobalUnique,
        ResolutionEvidenceDto::VendorRule { provider } => ResolutionEvidence::VendorRule {
            provider: ProviderId::new(provider.as_str()).map_err(|_| ())?,
        },
        ResolutionEvidenceDto::GleifIsinMapping => ResolutionEvidence::GleifIsinMapping,
        ResolutionEvidenceDto::GleifRegisteredAs => ResolutionEvidence::GleifRegisteredAs,
        ResolutionEvidenceDto::OpenDataCrossReference { via } => {
            ResolutionEvidence::OpenDataCrossReference { via: kind(via)? }
        }
        ResolutionEvidenceDto::HumanConfirmed => ResolutionEvidence::HumanConfirmed,
        ResolutionEvidenceDto::AmbiguousCandidates { n } => {
            ResolutionEvidence::AmbiguousCandidates { n: *n }
        }
        ResolutionEvidenceDto::FuzzyName { score_milli } => ResolutionEvidence::FuzzyName {
            score_milli: *score_milli,
        },
        ResolutionEvidenceDto::ConflictDetected => ResolutionEvidence::ConflictDetected,
    })
}

fn resolved(dto: &ResolvedIdentityMirrorDto) -> Result<ResolvedIdentity, ()> {
    // `ResolvedIdentity::new` re-checks the canonical FIGI rule and refuses
    // non-deterministic evidence, so a host reply can never smuggle in a weaker identity.
    ResolvedIdentity::new(
        family(&dto.family)?,
        dto.symbol_display.clone(),
        opt(dto.exchange.as_ref(), |s| ExchangeMic::parse(s).ok())?,
        dto.asset_class,
        opt(dto.issuer_lei.as_ref(), |s| Lei::parse(s).ok())?,
        opt(dto.issuer_open_data_id.as_ref(), |s| {
            OpenDataId::parse(s).ok()
        })?,
        evidence(&dto.evidence)?,
        dto.known_at.parse().map_err(|_| ())?,
    )
    .map_err(|_| ())
}

/// The domain result of a wire reply; a reply that does not convert is `Unavailable`.
#[must_use]
pub fn resolution_from_dto(dto: &IdentityResolutionDto) -> IdentityResolution {
    match dto {
        IdentityResolutionDto::Resolved(r) => match resolved(r) {
            Ok(identity) => IdentityResolution::Resolved(identity),
            Err(()) => {
                tracing::warn!(target: "sentinel::host", "identity reply did not convert");
                IdentityResolution::Unavailable {
                    reason: UnavailableReason::Upstream,
                }
            }
        },
        IdentityResolutionDto::Ambiguous { candidates } => IdentityResolution::Ambiguous {
            candidates: *candidates,
        },
        IdentityResolutionDto::NotFound => IdentityResolution::NotFound,
        IdentityResolutionDto::Unavailable { reason: r } => {
            IdentityResolution::Unavailable { reason: reason(*r) }
        }
    }
}

impl IdentityResolutionPort for HostIdentityPort {
    fn resolve<'a>(&'a self, lookup: &'a IdentityLookup) -> IdentityFuture<'a> {
        Box::pin(async move {
            let Some(dto) = lookup_to_dto(lookup) else {
                return IdentityResolution::NotFound;
            };
            let call = self
                .host
                .call::<_, IdentityResolutionDto>(ControlOp::IdentityResolve, &dto);
            match tokio::time::timeout(IDENTITY_REMOTE_TIMEOUT, call).await {
                Ok(Ok(reply)) => resolution_from_dto(&reply),
                Ok(Err(_)) => IdentityResolution::Unavailable {
                    reason: UnavailableReason::Upstream,
                },
                Err(_) => IdentityResolution::Unavailable {
                    reason: UnavailableReason::Timeout,
                },
            }
        })
    }
}
