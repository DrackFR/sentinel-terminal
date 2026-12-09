//! Single error type of the ingestion engine (Rule S2: no panics on fallible paths).
//!
//! Messages never embed URLs with query strings, tokens or `Authorization`
//! headers (Rule S5). Every `Display` passes through [`redact_text`] as a second line
//! of defence (SPEC-0028 §4.1).

use std::fmt;
use std::time::Duration;

use sentinel_core::{CoreError, ProviderId};
use thiserror::Error;

use crate::http::redact::redact_text;
use crate::policy::FetchMode;

/// Fixed `Display` of an invalid request URL. It never chains the source error, which
/// may echo the URL (SPEC-0028 §4.1).
pub const INVALID_URL_TEXT: &str = "invalid request URL";

/// Classifier of a [`ProviderError::Transport`] failure (SPEC-0028 §4.1).
///
/// The kind is encoded by `transport.rs` as a `[tag] ` prefix of the message, so the
/// `Transport(String)` shape that other Specs construct and match stays unchanged. A
/// message without a known prefix is *unclassified*: it is neither retried nor counted
/// by the circuit breaker.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum TransportKind {
    /// TCP / DNS connect failure.
    Connect,
    /// Request or connect timeout.
    Timeout,
    /// Connection reset or HTTP/2 stream error before a response head.
    Reset,
    /// Failure while reading a response body whose head already arrived.
    BodyRead,
    /// TLS certificate or handshake failure.
    Tls,
    /// The request URL was rejected (parse error, unsupported scheme).
    InvalidUrl,
}

impl TransportKind {
    /// Every kind, in table order.
    pub const ALL: [Self; 6] = [
        Self::Connect,
        Self::Timeout,
        Self::Reset,
        Self::BodyRead,
        Self::Tls,
        Self::InvalidUrl,
    ];

    /// Whether the gateway retries this kind (idempotent requests only).
    #[must_use]
    pub const fn retried(self) -> bool {
        matches!(
            self,
            Self::Connect | Self::Timeout | Self::Reset | Self::BodyRead
        )
    }

    /// Whether the circuit breaker counts this kind as unhealthy.
    #[must_use]
    pub const fn counted_by_breaker(self) -> bool {
        self.retried()
    }

    const fn tag(self) -> &'static str {
        match self {
            Self::Connect => "[connect] ",
            Self::Timeout => "[timeout] ",
            Self::Reset => "[reset] ",
            Self::BodyRead => "[body-read] ",
            Self::Tls => "[tls] ",
            Self::InvalidUrl => "",
        }
    }

    /// Classifies a transport message produced by [`ProviderError::transport`].
    #[must_use]
    pub fn of_message(message: &str) -> Option<Self> {
        if message == INVALID_URL_TEXT {
            return Some(Self::InvalidUrl);
        }
        Self::ALL
            .into_iter()
            .filter(|k| *k != Self::InvalidUrl)
            .find(|k| message.starts_with(k.tag()))
    }
}

/// Errors raised by the ingestion engine and its connectors.
///
/// `Debug` prints the redacted `Display` text, so `{:?}` cannot leak either (Rule S5).
#[derive(Clone, Error)]
pub enum ProviderError {
    /// A `provider.toml` manifest failed to parse or validate.
    #[error("invalid manifest: {}", r(.0))]
    Manifest(String),
    /// Invalid rate-limiter configuration or request cost.
    #[error("rate limit: {}", r(.0))]
    RateLimit(String),
    /// The configured request budget (e.g. Brapi 500,000 req/month) is exhausted.
    #[error("request budget exhausted: {}", r(.0))]
    BudgetExhausted(String),
    /// Transport failure (connect, TLS, timeout). Already stripped of the URL. The
    /// failure class is read with [`ProviderError::transport_kind`].
    #[error("{}", TransportDisplay(.0))]
    Transport(String),
    /// Non-success HTTP status after retries.
    #[error("http status {status} from {}", r(host))]
    Status {
        /// HTTP status code.
        status: u16,
        /// Host only (never path or query).
        host: String,
    },
    /// HTTP 429 (or 503 with `Retry-After`) persisted, or its wait exceeds the
    /// per-call maximum.
    #[error("throttled by {}; retry after {retry_after:?}", r(host))]
    Throttled {
        /// Host only.
        host: String,
        /// Suggested wait.
        retry_after: Duration,
    },
    /// The vendor payload did not match the documented format.
    #[error("malformed {provider} payload: {}", r(reason))]
    Parse {
        /// Provider id.
        provider: &'static str,
        /// Human-readable reason (no secrets).
        reason: String,
    },
    /// A vendor symbol could not be resolved to a canonical FIGI (Rule D1).
    #[error("unresolved vendor symbol `{}` for {provider}", r(symbol))]
    Unresolved {
        /// Provider id.
        provider: &'static str,
        /// Vendor symbol.
        symbol: String,
    },
    /// The canonical request cannot be expressed as a vendor query.
    #[error("unsupported request: {}", r(.0))]
    Unsupported(String),
    /// Invalid connector / gateway configuration (e.g. a malformed `User-Agent`).
    #[error("invalid configuration: {}", r(.0))]
    InvalidConfig(String),
    /// Breaker open: request not sent. `retry_after` >= 1 s (PersonalBB semantics).
    #[error("circuit open for {provider}; retry after {retry_after:?}")]
    CircuitOpen {
        /// Provider whose breaker is open.
        provider: ProviderId,
        /// Time until the next probe may run (at least 1 s).
        retry_after: Duration,
    },
    /// Local saturation (admission caps or the max-wait guard). Never counted by the breaker.
    #[error("saturated towards {}; waited {waited:?}", r(host))]
    Saturated {
        /// Host only.
        host: String,
        /// Time spent waiting before giving up.
        waited: Duration,
    },
    /// The provider's fetch mode needs a user grant the host did not supply (§4.3.5).
    #[error("opt-in required for {provider} (fetch mode {fetch_mode:?})")]
    OptInRequired {
        /// Provider id.
        provider: ProviderId,
        /// The provider's fetch mode.
        fetch_mode: FetchMode,
    },
    /// Policy gate (§4.3): the provider has no row, or the row contradicts its manifest.
    #[error("policy: {}", r(.0))]
    Policy(String),
    /// Canonical domain error.
    #[error("{}", r(&.0.to_string()))]
    Core(#[from] CoreError),
}

impl fmt::Debug for ProviderError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_tuple("ProviderError")
            .field(&self.to_string())
            .finish()
    }
}

/// Redacts free text for `Display` (no registered secrets at this layer).
fn r(text: &str) -> String {
    redact_text(text, &[])
}

/// `Display` of [`ProviderError::Transport`]: the fixed invalid-URL text, or the
/// redacted message without its kind tag.
struct TransportDisplay<'a>(&'a String);

impl fmt::Display for TransportDisplay<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let msg = self.0.as_str();
        if msg == INVALID_URL_TEXT {
            return f.write_str(INVALID_URL_TEXT);
        }
        write!(f, "transport error: {}", r(msg))
    }
}

impl ProviderError {
    pub(crate) fn parse(provider: &'static str, reason: impl Into<String>) -> Self {
        Self::Parse {
            provider,
            reason: reason.into(),
        }
    }

    /// A classified transport failure. `detail` must not contain the URL.
    #[must_use]
    pub fn transport(kind: TransportKind, detail: impl fmt::Display) -> Self {
        if kind == TransportKind::InvalidUrl {
            return Self::invalid_url();
        }
        Self::Transport(format!("{}{detail}", kind.tag()))
    }

    /// The fixed, unchained invalid-URL error (`Display` == [`INVALID_URL_TEXT`]).
    #[must_use]
    pub fn invalid_url() -> Self {
        Self::Transport(INVALID_URL_TEXT.to_owned())
    }

    /// The transport failure class, if this is a classified transport error.
    #[must_use]
    pub fn transport_kind(&self) -> Option<TransportKind> {
        match self {
            Self::Transport(msg) => TransportKind::of_message(msg),
            _ => None,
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

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]
    use super::*;

    #[test]
    fn transport_kinds_round_trip_through_the_message() {
        for kind in TransportKind::ALL {
            let err = ProviderError::transport(kind, "detail");
            assert_eq!(err.transport_kind(), Some(kind), "{err}");
        }
        assert_eq!(
            ProviderError::Transport("connection reset".into()).transport_kind(),
            None,
            "an untagged message is unclassified"
        );
        assert_eq!(ProviderError::invalid_url().to_string(), INVALID_URL_TEXT);
        assert_eq!(
            ProviderError::transport(TransportKind::Connect, "refused").to_string(),
            "transport error: [connect] refused"
        );
    }

    #[test]
    fn retry_and_breaker_classes_follow_the_table() {
        use TransportKind::*;
        for k in [Connect, Timeout, Reset, BodyRead] {
            assert!(k.retried() && k.counted_by_breaker(), "{k:?}");
        }
        for k in [Tls, InvalidUrl] {
            assert!(!k.retried() && !k.counted_by_breaker(), "{k:?}");
        }
    }
}
