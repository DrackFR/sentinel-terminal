//! News errors and item-reject reasons (SPEC-0032 §4.7, §4.9.4).
//!
//! `Display` and `Debug` carry only fixed text, the provider id, an HTTP status, a
//! byte length or a reason label: never a headline, a lead, an item URL, a query
//! string, a key or any payload excerpt (§4.7.6, Rule S5).

use thiserror::Error;

use crate::error::ProviderError;

/// Fail-closed refusals of the XML guard (§4.7.2).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum XmlError {
    /// Any `<!DOCTYPE`.
    Doctype,
    /// An entity reference other than the five predefined XML entities.
    UnknownEntity,
    /// A numeric character reference naming a character XML 1.0 forbids.
    InvalidCharRef,
    /// A processing instruction other than the leading XML declaration.
    ProcessingInstruction,
    /// Element depth above 32.
    TooDeep,
    /// More than 200,000 parse events.
    TooManyEvents,
    /// An attribute value above 8,192 bytes.
    AttributeTooLong,
    /// A declared encoding other than UTF-8, ISO-8859-1, Latin-1 or Windows-1252.
    UnsupportedEncoding,
    /// Invalid UTF-8 (no silent fallback).
    InvalidUtf8,
    /// Root other than `<rss version="2.0">` or an Atom `<feed>`.
    UnsupportedRoot,
    /// Not well-formed XML (mismatched tags, text outside the root, bad syntax).
    Malformed,
}

impl XmlError {
    /// Stable label (logs, `Display`).
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Doctype => "doctype",
            Self::UnknownEntity => "unknown_entity",
            Self::InvalidCharRef => "invalid_char_ref",
            Self::ProcessingInstruction => "processing_instruction",
            Self::TooDeep => "too_deep",
            Self::TooManyEvents => "too_many_events",
            Self::AttributeTooLong => "attribute_too_long",
            Self::UnsupportedEncoding => "unsupported_encoding",
            Self::InvalidUtf8 => "invalid_utf8",
            Self::UnsupportedRoot => "unsupported_root",
            Self::Malformed => "malformed",
        }
    }
}

/// Why one candidate item was dropped (§4.6, §4.7, §4.12). Counted per kind in
/// `NewsPollStats::rejected`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum ItemReject {
    /// Headline empty after sanitization.
    MissingHeadline,
    /// Headline above 400 characters (never truncated).
    HeadlineTooLong,
    /// No link.
    MissingLink,
    /// Not `https`, or not parseable as a URL.
    InsecureLink,
    /// Host not in the descriptor's `link_hosts`, an IP literal, userinfo or a port other than 443.
    ForeignHost,
    /// Serialized link above 2048 bytes.
    LinkTooLong,
    /// `Source`-basis publication older than the descriptor's `max_item_age`.
    TooOld,
    /// Removed by a per-source rule (IBGE `tipo` / `editorias`).
    Filtered,
    /// Another candidate with the same `id` was kept in this cycle (§4.4.3 rule 4).
    DuplicateInResponse,
    /// A normalized candidate failed `NewsItem::validate` (defensive; never emitted).
    Invalid,
}

/// Alias used by `NewsPollStats::rejected` (§4.9.4).
pub type ItemRejectKind = ItemReject;

impl ItemReject {
    /// Stable label (logs).
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::MissingHeadline => "missing_headline",
            Self::HeadlineTooLong => "headline_too_long",
            Self::MissingLink => "missing_link",
            Self::InsecureLink => "insecure_link",
            Self::ForeignHost => "foreign_host",
            Self::LinkTooLong => "link_too_long",
            Self::TooOld => "too_old",
            Self::Filtered => "filtered",
            Self::DuplicateInResponse => "duplicate_in_response",
            Self::Invalid => "invalid",
        }
    }
}

/// Coarse class of a gateway failure; the gateway's own text (host, path) is not kept.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum GatewayFailure {
    /// HTTP 429 (or 503 with `Retry-After`) persisted.
    Throttled,
    /// Circuit breaker open.
    CircuitOpen,
    /// Local saturation or max-wait guard.
    Saturated,
    /// Connect, TLS, timeout or body-read failure.
    Transport,
    /// Request budget exhausted.
    Budget,
    /// Policy, opt-in or configuration refusal.
    Refused,
    /// Anything else.
    Other,
}

impl GatewayFailure {
    /// Stable label.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Throttled => "throttled",
            Self::CircuitOpen => "circuit_open",
            Self::Saturated => "saturated",
            Self::Transport => "transport",
            Self::Budget => "budget",
            Self::Refused => "refused",
            Self::Other => "other",
        }
    }
}

/// Error of the news ingestion path.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum NewsError {
    /// The source is `OptInBlocked` or descriptor-only (§4.1). Unconditional.
    #[error("news source {provider} is blocked: {reason}")]
    Blocked {
        /// Provider id.
        provider: &'static str,
        /// Fixed reason (pre-flight id).
        reason: &'static str,
    },
    /// Body above 2 MiB; refused before any parse event.
    #[error("news response too large: {len} bytes")]
    TooLarge {
        /// Body length in bytes.
        len: usize,
    },
    /// HTTP status outside 200–299.
    #[error("news response http status {status}")]
    Http {
        /// Status code.
        status: u16,
    },
    /// The gateway failed without an HTTP status.
    #[error("news gateway failure: {}", .0.as_str())]
    Gateway(GatewayFailure),
    /// XML guard refusal.
    #[error("news xml refused: {}", .0.as_str())]
    Xml(XmlError),
    /// A JSON payload did not have the expected shape (fixed reason, never an excerpt).
    #[error("news json malformed: {0}")]
    Json(&'static str),
    /// `parse` called with an endpoint index the descriptor does not have.
    #[error("news endpoint index {0} out of range")]
    Endpoint(usize),
    /// Invalid configuration (for example the SEC declared User-Agent).
    #[error("news configuration invalid: {0}")]
    Config(&'static str),
    /// An item or identifier failed core validation (field name only).
    #[error("news item invalid: {0}")]
    Invalid(&'static str),
    /// Restart state refused (fixed reason).
    #[error("news state invalid: {0}")]
    State(&'static str),
}

impl From<XmlError> for NewsError {
    fn from(e: XmlError) -> Self {
        Self::Xml(e)
    }
}

impl NewsError {
    /// Maps a gateway error without keeping its text (host, path, query).
    #[must_use]
    pub fn from_gateway(err: &ProviderError) -> Self {
        match err {
            ProviderError::Status { status, .. } => Self::Http { status: *status },
            ProviderError::Throttled { .. } => Self::Gateway(GatewayFailure::Throttled),
            ProviderError::CircuitOpen { .. } => Self::Gateway(GatewayFailure::CircuitOpen),
            ProviderError::Saturated { .. } | ProviderError::RateLimit(_) => {
                Self::Gateway(GatewayFailure::Saturated)
            }
            ProviderError::Transport(_) => Self::Gateway(GatewayFailure::Transport),
            ProviderError::BudgetExhausted(_) => Self::Gateway(GatewayFailure::Budget),
            ProviderError::OptInRequired { .. }
            | ProviderError::Policy(_)
            | ProviderError::InvalidConfig(_)
            | ProviderError::Unsupported(_) => Self::Gateway(GatewayFailure::Refused),
            _ => Self::Gateway(GatewayFailure::Other),
        }
    }

    /// Whether this is the status gate refusal.
    #[must_use]
    pub fn is_blocked(&self) -> bool {
        matches!(self, Self::Blocked { .. })
    }
}
