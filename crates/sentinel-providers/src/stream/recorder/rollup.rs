//! Pure OHLCV roll-up of recorded trades (SPEC-0007 §4.6.8).
//!
//! Bars are built per 60 s base bucket first; a coarser interval is always the roll-up
//! of the 60 s bars, so `rollup_bars(bars_from_trades(t, 60)?, k)? ==
//! bars_from_trades(t, k)?` holds bit for bit. Empty buckets have no row and nothing is
//! forward-filled.

use std::collections::{BTreeMap, HashSet};

use sentinel_core::{InstrumentKey, RawOhlcvBar, TradeTick};

use crate::stream::error::StreamError;

/// Base bucket width.
pub const BASE_BAR_SECS: u32 = 60;

const NS_PER_SEC: i64 = 1_000_000_000;

/// One bar of one instrument.
#[derive(Debug, Clone, PartialEq)]
pub struct TradeBar {
    /// Instrument.
    pub instrument: InstrumentKey,
    /// Positive multiple of [`BASE_BAR_SECS`].
    pub interval_secs: u32,
    /// `timestamp_ns` = bucket start (venue event time); `volume` = Σ size.
    pub bar: RawOhlcvBar,
    /// Non-empty 60 s base buckets inside the bar.
    pub n: u32,
    /// Trades aggregated.
    pub trade_count: u64,
}

fn interval_ns(interval_secs: u32) -> Result<i64, StreamError> {
    if interval_secs == 0 || !interval_secs.is_multiple_of(BASE_BAR_SECS) {
        return Err(StreamError::recorder(format!(
            "interval_secs must be a positive multiple of {BASE_BAR_SECS}"
        )));
    }
    Ok(i64::from(interval_secs) * NS_PER_SEC)
}

/// Bars of `interval_secs` from trades given in received order.
///
/// Liquidations, zero sizes and repeated `trade_id`s (per instrument, first capture
/// wins) are excluded.
pub fn bars_from_trades(
    trades: &[TradeTick],
    interval_secs: u32,
) -> Result<Vec<TradeBar>, StreamError> {
    interval_ns(interval_secs)?;
    let base = base_bars(trades)?;
    if interval_secs == BASE_BAR_SECS {
        return Ok(base);
    }
    rollup_bars(&base, interval_secs)
}

fn base_bars(trades: &[TradeTick]) -> Result<Vec<TradeBar>, StreamError> {
    let width = interval_ns(BASE_BAR_SECS)?;
    let mut seen: HashSet<(String, &str)> = HashSet::new();
    // (instrument display, bucket) → (instrument, [(timestamp, input index, price, size)])
    type Bucket<'a> = (&'a InstrumentKey, Vec<(i64, usize, f64, f64)>);
    let mut buckets: BTreeMap<(String, i64), Bucket<'_>> = BTreeMap::new();
    for (i, t) in trades.iter().enumerate() {
        if t.is_liquidation || t.size == 0.0 {
            continue;
        }
        let key = t.instrument.to_string();
        if let Some(id) = t.trade_id.as_deref() {
            if !seen.insert((key.clone(), id)) {
                continue;
            }
        }
        let start = t.timestamp_ns.div_euclid(width) * width;
        buckets
            .entry((key, start))
            .or_insert_with(|| (&t.instrument, Vec::new()))
            .1
            .push((t.timestamp_ns, i, t.price, t.size));
    }
    let mut out = Vec::with_capacity(buckets.len());
    for ((_, start), (instrument, mut rows)) in buckets {
        rows.sort_by_key(|r| (r.0, r.1));
        let Some(first) = rows.first() else {
            continue;
        };
        let mut bar = RawOhlcvBar {
            timestamp_ns: start,
            open: first.2,
            high: first.2,
            low: first.2,
            close: first.2,
            volume: 0.0,
        };
        for &(_, _, price, size) in &rows {
            bar.high = bar.high.max(price);
            bar.low = bar.low.min(price);
            bar.close = price;
            bar.volume += size;
        }
        out.push(TradeBar {
            instrument: instrument.clone(),
            interval_secs: BASE_BAR_SECS,
            bar,
            n: 1,
            trade_count: rows.len() as u64,
        });
    }
    Ok(out)
}

/// Rolls bars of one interval up into `interval_secs` (a multiple of it).
pub fn rollup_bars(bars: &[TradeBar], interval_secs: u32) -> Result<Vec<TradeBar>, StreamError> {
    let width = interval_ns(interval_secs)?;
    let Some(first) = bars.first() else {
        return Ok(Vec::new());
    };
    let input = first.interval_secs;
    if bars.iter().any(|b| b.interval_secs != input) {
        return Err(StreamError::recorder("mixed input intervals"));
    }
    if input == 0 || !interval_secs.is_multiple_of(input) {
        return Err(StreamError::recorder(
            "target interval is not a multiple of the input interval",
        ));
    }
    let mut groups: BTreeMap<(String, i64), Vec<(i64, usize)>> = BTreeMap::new();
    for (i, b) in bars.iter().enumerate() {
        let start = b.bar.timestamp_ns.div_euclid(width) * width;
        groups
            .entry((b.instrument.to_string(), start))
            .or_default()
            .push((b.bar.timestamp_ns, i));
    }
    let mut out = Vec::with_capacity(groups.len());
    for ((_, start), mut members) in groups {
        members.sort_unstable();
        let Some(&(_, head)) = members.first() else {
            continue;
        };
        let h = &bars[head];
        let mut acc = TradeBar {
            instrument: h.instrument.clone(),
            interval_secs,
            bar: RawOhlcvBar {
                timestamp_ns: start,
                open: h.bar.open,
                high: h.bar.high,
                low: h.bar.low,
                close: h.bar.close,
                volume: 0.0,
            },
            n: 0,
            trade_count: 0,
        };
        for &(_, i) in &members {
            let b = &bars[i];
            acc.bar.high = acc.bar.high.max(b.bar.high);
            acc.bar.low = acc.bar.low.min(b.bar.low);
            acc.bar.close = b.bar.close;
            acc.bar.volume += b.bar.volume;
            acc.n = acc.n.saturating_add(b.n);
            acc.trade_count = acc.trade_count.saturating_add(b.trade_count);
        }
        out.push(acc);
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used, clippy::float_cmp)]
    use sentinel_core::TradeSide;

    use super::*;

    const T0: i64 = 1_796_601_600_000_000_000;

    fn vector() -> Vec<TradeTick> {
        let inst = InstrumentKey::Venue("binance:BTCUSDT".parse().unwrap());
        [
            (0, 100.0, 1.0, false, "1"),
            (10, 101.5, 0.5, false, "2"),
            (59, 99.25, 2.0, false, "3"),
            (61, 100.5, 1.0, false, "4"),
            (75, 100.75, 0.25, true, "L1"),
            (75, 100.5, 1.0, false, "4"),
            (250, 102.0, 4.0, false, "5"),
            (299, 101.0, 1.0, false, "6"),
            (300, 103.0, 0.5, false, "7"),
        ]
        .into_iter()
        .map(|(s, price, size, liq, id)| TradeTick {
            instrument: inst.clone(),
            timestamp_ns: T0 + s * NS_PER_SEC,
            price,
            size,
            aggressor: TradeSide::Unknown,
            is_liquidation: liq,
            trade_id: Some(id.to_owned()),
        })
        .collect()
    }

    fn row(b: &TradeBar) -> (i64, f64, f64, f64, f64, f64, u32, u64) {
        (
            (b.bar.timestamp_ns - T0) / NS_PER_SEC,
            b.bar.open,
            b.bar.high,
            b.bar.low,
            b.bar.close,
            b.bar.volume,
            b.n,
            b.trade_count,
        )
    }

    #[test]
    fn test_vector_gives_the_tabled_bars_bit_for_bit() {
        let v = vector();
        let m1: Vec<_> = bars_from_trades(&v, 60).unwrap().iter().map(row).collect();
        assert_eq!(
            m1,
            [
                (0, 100.0, 101.5, 99.25, 99.25, 3.5, 1, 3),
                (60, 100.5, 100.5, 100.5, 100.5, 1.0, 1, 1),
                (240, 102.0, 102.0, 101.0, 101.0, 5.0, 1, 2),
                (300, 103.0, 103.0, 103.0, 103.0, 0.5, 1, 1),
            ]
        );
        assert!(!m1.iter().any(|r| r.0 == 120 || r.0 == 180));
        let m5: Vec<_> = bars_from_trades(&v, 300).unwrap().iter().map(row).collect();
        assert_eq!(
            m5,
            [
                (0, 100.0, 102.0, 99.25, 101.0, 9.5, 3, 6),
                (300, 103.0, 103.0, 103.0, 103.0, 0.5, 1, 1),
            ]
        );
        let base = bars_from_trades(&v, 60).unwrap();
        for k in [120, 300, 600, 3_600] {
            assert_eq!(
                rollup_bars(&base, k).unwrap(),
                bars_from_trades(&v, k).unwrap()
            );
        }
        assert!(bars_from_trades(&v, 300)
            .unwrap()
            .iter()
            .all(|b| b.interval_secs == 300));
    }

    #[test]
    fn invalid_intervals_are_rejected() {
        let v = vector();
        for bad in [0, 90] {
            assert!(matches!(
                bars_from_trades(&v, bad),
                Err(StreamError::Recorder(_))
            ));
        }
        let base = bars_from_trades(&v, 60).unwrap();
        let m5 = bars_from_trades(&v, 300).unwrap();
        assert!(matches!(
            rollup_bars(&base, 90),
            Err(StreamError::Recorder(_))
        ));
        let mut mixed = base.clone();
        mixed.extend(m5.iter().cloned());
        assert!(matches!(
            rollup_bars(&mixed, 600),
            Err(StreamError::Recorder(_))
        ));
        assert!(matches!(
            rollup_bars(&m5, 420),
            Err(StreamError::Recorder(_))
        ));
        assert!(rollup_bars(&[], 300).unwrap().is_empty());
    }
}
