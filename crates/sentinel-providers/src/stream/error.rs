//! [`StreamError`]: the error type of the streaming layer (SPEC-0007 §4.7).
//!
//! `ProviderError` is protected (SPEC-0004), so stream failures live here and convert
//! into it at the crate boundary. No variant ever carries a URL with a query string, a
//! token, a signed header or key material (Rule S5).

use sentinel_core::CoreError;
use thiserror::Error;

use crate::error::ProviderError;

/// Errors raised by the streaming connectors, the WebSocket supervisor and the recorder.
#[derive(Debug, Error)]
pub enum StreamError {
    /// A subscription asked for more unique symbols than the venue allows.
    #[error("subscription limit exceeded: {requested} symbols requested, max {max}")]
    SubscriptionLimitExceeded {
        /// Hard cap.
        max: usize,
        /// Unique symbols requested.
        requested: usize,
    },
    /// A frame or REST payload did not match the venue protocol.
    #[error("{venue} protocol error: {reason}")]
    Protocol {
        /// Venue id.
        venue: &'static str,
        /// Reason (no payload secrets).
        reason: String,
    },
    /// A venue sequence number skipped (the book must resync).
    #[error("{venue} sequence gap: expected {expected}, got {got}")]
    SequenceGap {
        /// Venue id.
        venue: &'static str,
        /// Expected sequence.
        expected: u64,
        /// Received sequence.
        got: u64,
    },
    /// A price did not map onto the venue tick grid (the frame is rejected).
    #[error("{venue} price off the tick grid")]
    OffTick {
        /// Venue id.
        venue: &'static str,
    },
    /// Handshake signing failed. Never contains key material.
    #[error("signing error: {0}")]
    Signing(String),
    /// Recorder failure.
    #[error("recorder error: {0}")]
    Recorder(String),
    /// A recorder integrity check failed (SHA-256, size, supersedes hash, or a rename
    /// target that already exists). `path` is relative to `parquet_root`.
    #[error("integrity violation at {path}: {reason}")]
    Integrity {
        /// Path relative to `parquet_root`, forward slashes.
        path: String,
        /// Static reason.
        reason: &'static str,
    },
    /// Local I/O failure.
    #[error("io error: {0}")]
    Io(#[from] std::io::Error),
    /// The stream or recorder is closed.
    #[error("stream closed")]
    Closed,
    /// Provider-layer failure (HTTP gateway, manifests, resolution).
    #[error(transparent)]
    Provider(#[from] ProviderError),
    /// Canonical domain error.
    #[error(transparent)]
    Core(#[from] CoreError),
}

impl StreamError {
    /// [`StreamError::Protocol`] shorthand.
    pub fn protocol(venue: &'static str, reason: impl Into<String>) -> Self {
        Self::Protocol {
            venue,
            reason: reason.into(),
        }
    }

    /// [`StreamError::Recorder`] shorthand.
    pub fn recorder(reason: impl Into<String>) -> Self {
        Self::Recorder(reason.into())
    }
}

impl From<StreamError> for ProviderError {
    fn from(err: StreamError) -> Self {
        match err {
            StreamError::SubscriptionLimitExceeded { .. } => Self::Unsupported(err.to_string()),
            StreamError::Protocol { venue, reason } => Self::parse(venue, reason),
            StreamError::SequenceGap { venue, .. } | StreamError::OffTick { venue } => {
                Self::parse(venue, err.to_string())
            }
            StreamError::Signing(_) => Self::InvalidConfig(err.to_string()),
            StreamError::Io(_)
            | StreamError::Recorder(_)
            | StreamError::Integrity { .. }
            | StreamError::Closed => Self::Transport(err.to_string()),
            StreamError::Provider(inner) => inner,
            StreamError::Core(inner) => Self::Core(inner),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    type Case = (StreamError, fn(&ProviderError) -> bool);

    #[test]
    fn maps_into_provider_error_families() {
        let cases: Vec<Case> = vec![
            (
                StreamError::SubscriptionLimitExceeded {
                    max: 50,
                    requested: 51,
                },
                |e| matches!(e, ProviderError::Unsupported(_)),
            ),
            (StreamError::protocol("binance", "bad frame"), |e| {
                matches!(
                    e,
                    ProviderError::Parse {
                        provider: "binance",
                        ..
                    }
                )
            }),
            (
                StreamError::SequenceGap {
                    venue: "kalshi",
                    expected: 2,
                    got: 4,
                },
                |e| {
                    matches!(
                        e,
                        ProviderError::Parse {
                            provider: "kalshi",
                            ..
                        }
                    )
                },
            ),
            (
                StreamError::OffTick {
                    venue: "hyperliquid",
                },
                |e| {
                    matches!(
                        e,
                        ProviderError::Parse {
                            provider: "hyperliquid",
                            ..
                        }
                    )
                },
            ),
            (StreamError::Signing("bad key".into()), |e| {
                matches!(e, ProviderError::InvalidConfig(_))
            }),
            (StreamError::recorder("x"), |e| {
                matches!(e, ProviderError::Transport(_))
            }),
            (
                StreamError::Integrity {
                    path: "a/b".into(),
                    reason: "sha256 mismatch",
                },
                |e| matches!(e, ProviderError::Transport(_)),
            ),
            (StreamError::Io(std::io::Error::other("x")), |e| {
                matches!(e, ProviderError::Transport(_))
            }),
            (StreamError::Closed, |e| {
                matches!(e, ProviderError::Transport(_))
            }),
            (
                StreamError::Provider(ProviderError::Unsupported("u".into())),
                |e| matches!(e, ProviderError::Unsupported(_)),
            ),
            (
                StreamError::Core(CoreError::InvalidPayload("p".into())),
                |e| matches!(e, ProviderError::Core(CoreError::InvalidPayload(_))),
            ),
        ];
        for (err, check) in cases {
            let text = err.to_string();
            let mapped = ProviderError::from(err);
            assert!(check(&mapped), "{text} -> {mapped:?}");
        }
    }
}
