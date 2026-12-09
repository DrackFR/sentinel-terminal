//! Frozen per-provider vendor symbol normalization rules (SPEC-0025 §4.3.5).

use std::sync::atomic::{AtomicU64, Ordering};

use sentinel_core::rosetta::{normalize_alias_symbol, ExchangeToken, FigiExchCode};
use sentinel_core::{ExchangeMic, ProviderId};

static VENDOR_RULE_MISSING_TOTAL: AtomicU64 = AtomicU64::new(0);

/// Counter `rosetta_vendor_rule_missing_total`: incremented whenever a vendor lookup
/// names a provider with no rule in the frozen table.
#[must_use]
pub fn vendor_rule_missing_total() -> u64 {
    VENDOR_RULE_MISSING_TOTAL.load(Ordering::Relaxed)
}

/// Maps a raw `(provider, vendor_symbol)` pair to `(normalized_ticker, ExchangeToken)`.
///
/// Frozen table (§4.3.5):
/// - `brapi`, `b3_cotahist`: symbol -> `Mic(BVMF)`
/// - `eodhd`: `SYM.EX` with `US` -> `FigiExch(US)`, `SA` -> `Mic(BVMF)`
/// - `tiingo`, `finnhub`: upper-case symbol -> `FigiExch(US)`
///
/// Providers absent from the table increment `rosetta_vendor_rule_missing_total` and
/// return `None`.
#[must_use]
pub fn apply_vendor_rule(
    provider: &ProviderId,
    raw_symbol: &str,
) -> Option<(String, ExchangeToken)> {
    let norm = normalize_alias_symbol(raw_symbol).ok()?;
    match provider.as_str() {
        "brapi" | "b3_cotahist" => {
            let bvmf = ExchangeMic::parse("BVMF").ok()?;
            Some((norm, ExchangeToken::Mic(bvmf)))
        }
        "eodhd" => {
            let (base, suffix) = norm.rsplit_once('.')?;
            if base.is_empty() {
                return None;
            }
            match suffix {
                "US" => Some((
                    base.to_owned(),
                    ExchangeToken::FigiExch(FigiExchCode::parse("US").ok()?),
                )),
                "SA" => Some((
                    base.to_owned(),
                    ExchangeToken::Mic(ExchangeMic::parse("BVMF").ok()?),
                )),
                _ => None,
            }
        }
        "tiingo" | "finnhub" => Some((
            norm,
            ExchangeToken::FigiExch(FigiExchCode::parse("US").ok()?),
        )),
        _ => {
            VENDOR_RULE_MISSING_TOTAL.fetch_add(1, Ordering::Relaxed);
            None
        }
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]
    use super::*;

    fn prov(s: &str) -> ProviderId {
        ProviderId::new(s).unwrap()
    }

    #[test]
    fn vendor_rules_match_frozen_table_and_count_unknown_providers() {
        let bvmf = ExchangeToken::Mic(ExchangeMic::parse("BVMF").unwrap());
        let us = ExchangeToken::FigiExch(FigiExchCode::parse("US").unwrap());

        assert_eq!(
            apply_vendor_rule(&prov("brapi"), "petr4"),
            Some(("PETR4".into(), bvmf.clone()))
        );
        assert_eq!(
            apply_vendor_rule(&prov("b3_cotahist"), "PETR4"),
            Some(("PETR4".into(), bvmf.clone()))
        );
        assert_eq!(
            apply_vendor_rule(&prov("eodhd"), "PETR4.SA"),
            Some(("PETR4".into(), bvmf))
        );
        assert_eq!(
            apply_vendor_rule(&prov("eodhd"), "AAPL.US"),
            Some(("AAPL".into(), us.clone()))
        );
        assert_eq!(apply_vendor_rule(&prov("eodhd"), "AAPL.XX"), None);
        assert_eq!(
            apply_vendor_rule(&prov("tiingo"), "aapl"),
            Some(("AAPL".into(), us.clone()))
        );
        assert_eq!(
            apply_vendor_rule(&prov("finnhub"), "AAPL"),
            Some(("AAPL".into(), us))
        );

        let before = vendor_rule_missing_total();
        assert_eq!(apply_vendor_rule(&prov("mystery_vendor"), "XYZ"), None);
        assert!(vendor_rule_missing_total() > before);
    }
}
