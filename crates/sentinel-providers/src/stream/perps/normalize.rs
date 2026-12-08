//! Mandatory microstructure normalizer (SPEC-0007 §4.4): exact venue tick grids,
//! funding normalization and contract / lot units.
//!
//! No quote is ever rounded or fabricated: a price either maps onto the venue grid
//! (within `1e-9` relative error) or the frame carrying it is rejected.

use std::fmt;

use sentinel_core::FundingRate;

use crate::stream::error::StreamError;

/// Relative tolerance of the tick-grid check.
pub const TICK_RELATIVE_TOLERANCE: f64 = 1e-9;
/// Binance funding interval when `fundingInfo` has no entry for the symbol (8 h).
pub const BINANCE_DEFAULT_FUNDING_SECS: u32 = 8 * 3_600;
/// Hyperliquid funding interval (hourly).
pub const HYPERLIQUID_FUNDING_SECS: u32 = 3_600;
/// Hyperliquid perps: at most `6 - szDecimals` price decimals.
pub const HYPERLIQUID_MAX_PERP_DECIMALS: u8 = 6;
/// Hyperliquid perps: at most 5 significant figures (integer prices exempt).
pub const HYPERLIQUID_SIG_FIGS: i32 = 5;

/// Venue tick rule.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum TickRule {
    /// Fixed tick (Binance `PRICE_FILTER.tickSize`, Polymarket `tick_size`, Kalshi 1 cent).
    Fixed {
        /// Tick size (> 0).
        tick: f64,
    },
    /// Hyperliquid: at most 5 significant figures, integer prices exempt, and at most
    /// `6 - sz_decimals` decimals.
    HyperliquidSigFigs {
        /// Asset `szDecimals` from `meta`.
        sz_decimals: u8,
    },
}

/// `10^exp` (exact for the small exponents used here).
fn pow10(exp: i32) -> f64 {
    10f64.powi(exp)
}

/// Decimal exponent `e` with `10^e <= x < 10^(e+1)` (x > 0, finite).
fn decimal_exponent(x: f64) -> i32 {
    // The float→int cast saturates; prices are far inside the i32 range.
    #[allow(clippy::cast_possible_truncation)]
    let mut e = x.log10().floor() as i32;
    if pow10(e) > x {
        e -= 1;
    }
    if pow10(e + 1) <= x {
        e += 1;
    }
    e
}

impl TickRule {
    /// Smallest grid unit the rule can produce (integer-tick key quantum).
    #[must_use]
    pub fn quantum(&self) -> f64 {
        match *self {
            Self::Fixed { tick } => tick,
            Self::HyperliquidSigFigs { sz_decimals } => {
                let decimals = HYPERLIQUID_MAX_PERP_DECIMALS.saturating_sub(sz_decimals);
                pow10(-i32::from(decimals))
            }
        }
    }

    /// Tick in force at `price`: `0.10` on Binance BTCUSDT, `1.00` at BTC `78,000` on
    /// Hyperliquid.
    #[must_use]
    pub fn tick_at(&self, price: f64) -> f64 {
        match *self {
            Self::Fixed { tick } => tick,
            Self::HyperliquidSigFigs { .. } => {
                let quantum = self.quantum();
                if !(price.is_finite() && price > 0.0) {
                    return quantum;
                }
                let sig = pow10(decimal_exponent(price) - (HYPERLIQUID_SIG_FIGS - 1));
                // Integer prices are always valid, so the tick never exceeds 1.
                sig.max(quantum).min(1.0)
            }
        }
    }

    /// Validates the rule itself (positive finite tick).
    pub fn validate(&self, venue: &'static str) -> Result<(), StreamError> {
        match *self {
            Self::Fixed { tick } if !(tick.is_finite() && tick > 0.0) => Err(
                StreamError::protocol(venue, "tick size must be positive and finite"),
            ),
            _ => Ok(()),
        }
    }

    /// Integer-tick key of `price` in units of [`TickRule::quantum`], or `None` when the
    /// price is off the venue grid, negative or non-finite.
    #[must_use]
    pub fn ticks(&self, price: f64) -> Option<i64> {
        if !price.is_finite() || price < 0.0 {
            return None;
        }
        let quantum = self.quantum();
        let units = (price / quantum).round();
        if !(units.is_finite() && units.abs() < 9.0e15) {
            return None;
        }
        let tolerance = TICK_RELATIVE_TOLERANCE * price.abs().max(quantum);
        if (units * quantum - price).abs() > tolerance {
            return None;
        }
        // In range (checked above), so the cast is exact.
        #[allow(clippy::cast_possible_truncation)]
        let units = units as i64;
        if let Self::HyperliquidSigFigs { .. } = self {
            #[allow(clippy::cast_possible_truncation)]
            let step = (self.tick_at(price) / quantum).round() as i64;
            if step > 1 && units % step != 0 {
                return None;
            }
        }
        Some(units)
    }

    /// Compact, deterministic description (Parquet `sentinel.tick_rule` metadata).
    #[must_use]
    pub fn describe(&self) -> String {
        self.to_string()
    }
}

impl fmt::Display for TickRule {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Fixed { tick } => write!(f, "fixed:{tick}"),
            Self::HyperliquidSigFigs { sz_decimals } => {
                write!(f, "hyperliquid_sig_figs:5:sz_decimals={sz_decimals}")
            }
        }
    }
}

/// Contract / lot multiplier read from deterministic symbol prefixes.
#[derive(Debug, Clone, Copy)]
pub struct LotMultiplier;

impl LotMultiplier {
    /// Multiplier `m` of a native symbol: `1000000`, `100000`, `10000`, `1000` and `1M`
    /// followed by an uppercase letter (any venue), and on Hyperliquid a lowercase `k`
    /// followed by an uppercase letter. `price_per_coin = price / m`,
    /// `size_base = qty * m`. A HIP-3 `dex:` prefix is ignored.
    #[must_use]
    pub fn from_symbol(venue: &str, symbol: &str) -> u64 {
        let symbol = symbol.rsplit_once(':').map_or(symbol, |(_, s)| s);
        let followed_by_upper =
            |rest: &str| rest.as_bytes().first().is_some_and(u8::is_ascii_uppercase);
        for (prefix, m) in [
            ("1000000", 1_000_000),
            ("100000", 100_000),
            ("10000", 10_000),
            ("1000", 1_000),
            ("1M", 1_000_000),
        ] {
            if let Some(rest) = symbol.strip_prefix(prefix) {
                if followed_by_upper(rest) {
                    return m;
                }
            }
        }
        if venue == "hyperliquid" {
            if let Some(rest) = symbol.strip_prefix('k') {
                if followed_by_upper(rest) {
                    return 1_000;
                }
            }
        }
        1
    }
}

/// Unit conversion for one instrument: native quotes → per-coin prices and base sizes.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Units {
    multiplier: f64,
}

impl Units {
    /// Units for a lot multiplier (`1` = identity).
    #[must_use]
    pub fn new(multiplier: u64) -> Self {
        // Multipliers are at most 1e6, exactly representable.
        #[allow(clippy::cast_precision_loss)]
        let multiplier = multiplier as f64;
        Self { multiplier }
    }

    /// Identity conversion.
    #[must_use]
    pub fn identity() -> Self {
        Self { multiplier: 1.0 }
    }

    /// Per-coin price.
    #[must_use]
    pub fn price(&self, native: f64) -> f64 {
        if self.multiplier == 1.0 {
            native
        } else {
            native / self.multiplier
        }
    }

    /// Base-asset size.
    #[must_use]
    pub fn size(&self, native: f64) -> f64 {
        if self.multiplier == 1.0 {
            native
        } else {
            native * self.multiplier
        }
    }
}

/// Canonical funding from a raw venue rate and its original interval.
pub fn funding(
    raw_rate: f64,
    interval_secs: u32,
    next_funding_ns: Option<i64>,
) -> Result<FundingRate, StreamError> {
    Ok(FundingRate::normalize(
        raw_rate,
        interval_secs,
        next_funding_ns,
    )?)
}

/// Parses a decimal string quote (venues send prices and sizes as strings).
pub fn parse_decimal(venue: &'static str, text: &str) -> Result<f64, StreamError> {
    text.parse::<f64>()
        .ok()
        .filter(|v| v.is_finite())
        .ok_or_else(|| StreamError::protocol(venue, "malformed decimal"))
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used, clippy::float_cmp)]
    use super::*;

    const HL_BTC: TickRule = TickRule::HyperliquidSigFigs { sz_decimals: 5 };
    const BN_BTC: TickRule = TickRule::Fixed { tick: 0.10 };

    #[test]
    fn hyperliquid_five_sig_figs_versus_binance_fixed_tick() {
        assert_eq!(HL_BTC.tick_at(78_000.0), 1.00);
        assert_eq!(BN_BTC.tick_at(78_000.0), 0.10);
        // 5 significant figures: 7,800.0 trades at 0.1, 78.000 at 0.001 but capped by
        // 6 - szDecimals = 1 decimal for BTC.
        assert_eq!(HL_BTC.tick_at(7_800.0), 0.1);
        assert_eq!(HL_BTC.tick_at(78.0), 0.1);
        // Integer prices are exempt: 123,456 is valid even with 6 significant figures.
        assert_eq!(HL_BTC.tick_at(123_456.0), 1.0);
        assert!(HL_BTC.ticks(123_456.0).is_some());
        // kPEPE (szDecimals 0): up to 6 decimals, 5 significant figures.
        let kpepe = TickRule::HyperliquidSigFigs { sz_decimals: 0 };
        assert_eq!(kpepe.tick_at(0.012345), 1e-6);
        assert!(kpepe.ticks(0.012345).is_some());
        assert!(kpepe.ticks(0.0123456).is_none());
        // Exact powers of ten do not fall into the wrong decade.
        assert_eq!(HL_BTC.tick_at(10_000.0), 1.0);
        assert_eq!(HL_BTC.tick_at(1_000.0), 0.1);
    }

    #[test]
    fn off_tick_prices_are_rejected_never_rounded() {
        assert!(HL_BTC.ticks(78_000.0).is_some());
        assert!(HL_BTC.ticks(78_001.0).is_some());
        assert!(HL_BTC.ticks(78_000.5).is_none(), "sub-tick at 5 sig figs");
        assert!(HL_BTC.ticks(7_800.05).is_none(), "beyond 1 decimal");
        assert!(BN_BTC.ticks(78_000.1).is_some());
        assert!(BN_BTC.ticks(78_000.15).is_none());
        assert!(BN_BTC.ticks(-1.0).is_none());
        assert!(BN_BTC.ticks(f64::NAN).is_none());
        // Floating noise far below 1e-9 relative is accepted.
        assert!(BN_BTC.ticks(0.1 + 0.2).is_some());
        let cents = TickRule::Fixed { tick: 0.01 };
        assert_eq!(cents.ticks(0.46), Some(46));
        assert!(cents.ticks(0.465).is_none());
        assert!(TickRule::Fixed { tick: 0.0 }.validate("x").is_err());
    }

    #[test]
    fn funding_from_one_hour_and_eight_hours_is_exact() {
        let hl = funding(0.000_012_5, HYPERLIQUID_FUNDING_SECS, None).unwrap();
        let bn = funding(0.0001, BINANCE_DEFAULT_FUNDING_SECS, Some(7)).unwrap();
        assert_eq!(hl.rate_8h, 0.0001);
        assert_eq!(bn.rate_8h, 0.0001);
        assert!((hl.apr - 0.1095).abs() < 1e-15, "{}", hl.apr);
        assert!((bn.apr - 0.1095).abs() < 1e-15, "{}", bn.apr);
        assert_eq!((hl.raw_rate, hl.interval_secs), (0.000_012_5, 3_600));
        assert_eq!((bn.raw_rate, bn.interval_secs), (0.0001, 28_800));
        // Binance 4 h symbols keep their interval.
        let four = funding(0.0001, 4 * 3_600, None).unwrap();
        assert_eq!(four.rate_8h, 0.0002);
        assert!(funding(f64::NAN, 3_600, None).is_err());
        assert!(funding(0.1, 0, None).is_err());
    }

    #[test]
    fn lot_multipliers_normalize_to_base_units() {
        assert_eq!(LotMultiplier::from_symbol("binance", "1000PEPEUSDT"), 1_000);
        assert_eq!(LotMultiplier::from_symbol("hyperliquid", "kPEPE"), 1_000);
        assert_eq!(
            LotMultiplier::from_symbol("binance", "1MBABYDOGEUSDT"),
            1_000_000
        );
        assert_eq!(
            LotMultiplier::from_symbol("binance", "1000000MOGUSDT"),
            1_000_000
        );
        assert_eq!(
            LotMultiplier::from_symbol("binance", "10000LADYSUSDT"),
            10_000
        );
        assert_eq!(LotMultiplier::from_symbol("binance", "BTCUSDT"), 1);
        assert_eq!(LotMultiplier::from_symbol("binance", "1INCHUSDT"), 1);
        assert_eq!(LotMultiplier::from_symbol("binance", "kPEPEUSDT"), 1);
        assert_eq!(LotMultiplier::from_symbol("hyperliquid", "BTC"), 1);
        assert_eq!(LotMultiplier::from_symbol("hyperliquid", "kBONK"), 1_000);
        let u = Units::new(LotMultiplier::from_symbol("binance", "1000PEPEUSDT"));
        assert_eq!(u.price(0.012_345_6), 0.012_345_6 / 1_000.0);
        assert_eq!(u.size(250.0), 250_000.0);
        let m = Units::new(LotMultiplier::from_symbol("binance", "1MBABYDOGEUSDT"));
        assert_eq!(m.size(3.0), 3_000_000.0);
        assert_eq!(Units::identity().price(1.5), 1.5);
    }

    #[test]
    fn decimals_parse_strictly() {
        assert_eq!(parse_decimal("x", "0.48").unwrap(), 0.48);
        assert!(parse_decimal("x", "NaN").is_err());
        assert!(parse_decimal("x", "").is_err());
        assert_eq!(HL_BTC.describe(), "hyperliquid_sig_figs:5:sz_decimals=5");
        assert_eq!(BN_BTC.describe(), "fixed:0.1");
    }
}
