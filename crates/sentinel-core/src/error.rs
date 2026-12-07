//! Single error type of the pure domain layer (Rule S2: no panics on fallible paths).

use thiserror::Error;

/// Error returned by every fallible operation of `sentinel-core`.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum CoreError {
    /// A validated identifier (FIGI, LEI, CNPJ, series key, ...) was malformed.
    #[error("invalid {kind}: {reason}")]
    InvalidIdentifier {
        /// Identifier family (e.g. `Figi`).
        kind: &'static str,
        /// Human-readable reason.
        reason: String,
    },
    /// A DataHub topic string was malformed or used a raw vendor symbol.
    #[error("invalid datahub topic `{0}`")]
    InvalidTopic(String),
    /// Corporate-action / OHLCV adjustment input was inconsistent.
    #[error("invalid adjustment input: {0}")]
    InvalidAdjustment(String),
    /// A DataHub `TopicPolicy` violated an invariant.
    #[error("invalid topic policy: {0}")]
    InvalidTopicPolicy(String),
    /// A `provider.toml` manifest was malformed or violated an invariant.
    #[error("invalid provider manifest: {0}")]
    InvalidManifest(String),
    /// Command-bar input could not be parsed.
    #[error("command parse error: {0}")]
    CommandParse(String),
    /// Arrow schema / record-batch construction failed.
    #[error("arrow error: {0}")]
    Arrow(String),
    /// A provider or DataHub implementation reported a failure.
    #[error("provider error: {0}")]
    Provider(String),
    /// A DataHub payload violated a value invariant (non-finite number, ordering, PM range, ...).
    #[error("invalid datahub payload: {0}")]
    InvalidPayload(String),
}

impl CoreError {
    pub(crate) fn identifier(kind: &'static str, reason: impl Into<String>) -> Self {
        Self::InvalidIdentifier {
            kind,
            reason: reason.into(),
        }
    }
}
