//! Single error type of the ingestion engine (Rule S2: no panics on fallible paths).
//!
//! Messages never embed URLs with query strings, tokens or `Authorization`
//! headers (Rule S5).

use std::time::Duration;

use sentinel_core::CoreError;
use thiserror::Error;

/// Errors raised by the ingestion engine and its connectors.
#[derive(Debug, Error)]
pub enum ProviderError {
    /// A `provider.toml` manifest failed to parse or validate.
    #[error("invalid manifest: {0}")]
    Manifest(String),
    /// Invalid rate-limiter configuration or request cost.
    #[error("rate limit: {0}")]
    RateLimit(String),
    /// The configured request budget (e.g. Brapi 500,000 req/month) is exhausted.
    #[error("request budget exhausted: {0}")]
    BudgetExhausted(String),
    /// Transport failure (connect, TLS, timeout). Already stripped of the URL.
    #[error("transport error: {0}")]
    Transport(String),
    /// Non-success HTTP status after retries.
    #[error("http status {status} from {host}")]
    Status {
        /// HTTP status code.
        status: u16,
        /// Host only (never path or query).
        host: String,
    },
    /// HTTP 429 persisted after all retries.
    #[error("throttled by {host}; retry after {retry_after:?}")]
    Throttled {
        /// Host only.
        host: String,
        /// Suggested wait.
        retry_after: Duration,
    },
    /// The vendor payload did not match the documented format.
    #[error("malformed {provider} payload: {reason}")]
    Parse {
        /// Provider id.
        provider: &'static str,
        /// Human-readable reason (no secrets).
        reason: String,
    },
    /// A vendor symbol could not be resolved to a canonical FIGI (Rule D1).
    #[error("unresolved vendor symbol `{symbol}` for {provider}")]
    Unresolved {
        /// Provider id.
        provider: &'static str,
        /// Vendor symbol.
        symbol: String,
    },
    /// The canonical request cannot be expressed as a vendor query.
    #[error("unsupported request: {0}")]
    Unsupported(String),
    /// Invalid connector / gateway configuration (e.g. a malformed `User-Agent`).
    #[error("invalid configuration: {0}")]
    InvalidConfig(String),
    /// Canonical domain error.
    #[error(transparent)]
    Core(#[from] CoreError),
}

impl ProviderError {
    pub(crate) fn parse(provider: &'static str, reason: impl Into<String>) -> Self {
        Self::Parse {
            provider,
            reason: reason.into(),
        }
    }
}

impl From<ProviderError> for CoreError {
    fn from(err: ProviderError) -> Self {
        match err {
            ProviderError::Core(core) => core,
            other => Self::Provider(other.to_string()),
        }
    }
}
