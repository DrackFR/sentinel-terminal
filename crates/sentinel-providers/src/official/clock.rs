//! Injectable clock and first-capture vintage stamping (SPEC-0004 Amendment A3, Rule D3).
//!
//! Sources without a vintage API (BCB SGS/Olinda, IBGE SIDRA, Brapi corporate actions
//! lacking `approvedOn`) are stamped with the **instant of first capture**, never with
//! the caller's `as_of_date`: a backfilled value is therefore invisible to point-in-time
//! queries that predate the capture.

use std::fmt::Write as _;
use std::sync::Arc;

use jiff::Timestamp;
use sentinel_core::VintageId;
use sha2::{Digest, Sha256};

use crate::error::ProviderError;

/// Source of "now" for first-capture stamping.
pub trait Clock: Send + Sync + std::fmt::Debug {
    /// Current instant.
    fn now(&self) -> Timestamp;
}

/// Wall clock.
#[derive(Debug, Clone, Copy, Default)]
pub struct SystemClock;

impl Clock for SystemClock {
    fn now(&self) -> Timestamp {
        Timestamp::now()
    }
}

/// Fixed clock for deterministic tests.
#[derive(Debug, Clone, Copy)]
pub struct FixedClock(pub Timestamp);

impl Clock for FixedClock {
    fn now(&self) -> Timestamp {
        self.0
    }
}

/// Default shared system clock.
#[must_use]
pub fn system_clock() -> Arc<dyn Clock> {
    Arc::new(SystemClock)
}

/// SHA-256 of `canonical`, lower-case hex.
#[must_use]
pub fn sha256_hex(canonical: &str) -> String {
    let digest = Sha256::digest(canonical.as_bytes());
    let mut out = String::with_capacity(64);
    for b in digest {
        let _ = write!(out, "{b:02x}");
    }
    out
}

/// `<prefix>-<capture YYYYMMDDTHHMMSSZ>-<sha256(canonical)>`: distinct for every
/// capture instant *and* for every value, so same-day revisions never collide.
pub fn capture_vintage(
    prefix: &str,
    captured_at: Timestamp,
    canonical: &str,
) -> Result<VintageId, ProviderError> {
    Ok(VintageId::new(capture_vintage_string(
        prefix,
        captured_at,
        canonical,
    ))?)
}

/// The unvalidated string form of [`capture_vintage`] (same format), used where the
/// caller stores a plain `String` (SPEC-0028 §4.6 vintage segments).
#[must_use]
pub fn capture_vintage_string(prefix: &str, captured_at: Timestamp, canonical: &str) -> String {
    let compact: String = captured_at.strftime("%Y%m%dT%H%M%SZ").to_string();
    format!("{prefix}-{compact}-{}", sha256_hex(canonical))
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]
    use super::*;

    #[test]
    fn vintage_changes_with_capture_instant_and_with_value() {
        let t1: Timestamp = "2026-12-07T12:00:00Z".parse().unwrap();
        let t2: Timestamp = "2026-12-07T18:30:00Z".parse().unwrap();
        let a = capture_vintage("bcb-sgs-1", t1, "2026-12-01|141.4").unwrap();
        let b = capture_vintage("bcb-sgs-1", t1, "2026-12-01|141.5").unwrap();
        let c = capture_vintage("bcb-sgs-1", t2, "2026-12-01|141.4").unwrap();
        assert_ne!(a, b);
        assert_ne!(a, c);
        assert!(a.as_str().starts_with("bcb-sgs-1-20261207T120000Z-"));
        assert_eq!(a.as_str().len(), "bcb-sgs-1-20261207T120000Z-".len() + 64);
    }

    #[test]
    fn sha256_matches_the_known_empty_digest() {
        assert_eq!(
            sha256_hex(""),
            "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
        );
    }
}
