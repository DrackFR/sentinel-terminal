//! Dedicated error type for `sentinel_providers::rosetta` (SPEC-0025 §4.3).
//!
//! Never modifies protected `ProviderError` and never embeds secrets, user-typed
//! symbols, request bodies or entity names (Rule S5).

use sentinel_core::CoreError;
use thiserror::Error;

use crate::error::ProviderError;

/// Fallible result error of the Rosetta connectors and [`crate::rosetta::RosettaService`].
#[derive(Debug, Error)]
pub enum RosettaError {
    /// Underlying HTTP gateway, rate-limiter, policy or manifest failure.
    #[error(transparent)]
    Provider(#[from] ProviderError),
    /// Pure core domain validation failure.
    #[error(transparent)]
    Core(#[from] CoreError),
    /// Persistence store failure (variant / fixed reason only, never paths or secrets).
    #[error("rosetta store error: {0}")]
    Store(String),
    /// OpenFIGI `/v3/mapping` returned a response array whose length did not match the job count.
    #[error("openfigi response length mismatch: expected {expected} elements, got {got}")]
    OpenFigiShape { expected: usize, got: usize },
    /// Attempted to dispatch more jobs than the endpoint cap (or received HTTP 413).
    #[error("rosetta batch too large: max {max}, got {got}")]
    BatchTooLarge { max: usize, got: usize },
    /// Malformed vendor JSON payload (fixed reason only, no payload echo).
    #[error("malformed {provider} payload: {reason}")]
    Parse {
        provider: &'static str,
        reason: &'static str,
    },
    /// Invalid connector or service configuration.
    #[error("invalid rosetta config: {0}")]
    InvalidConfig(&'static str),
}
