//! Integer-tick local order book shared by the connectors and replay (SPEC-0007 §4.1).
//!
//! Levels are keyed by integer ticks (`i64`, in units of the [`TickRule`] quantum) in
//! `BTreeMap`s, and keep the venue's exact `f64` price for publication. A price that
//! does not map onto the grid within `1e-9` relative error rejects the whole frame as
//! [`StreamError::OffTick`]; prices are never rounded and sub-tick levels are never
//! fabricated. `size == 0.0` removes a level.

use std::collections::BTreeMap;

use sentinel_core::{BookLevel, BookSide};

use crate::stream::error::StreamError;
use crate::stream::perps::normalize::{TickRule, Units};

/// Size update carried by a venue delta.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum SizeUpdate {
    /// New absolute size at the level (`0.0` removes).
    Absolute(f64),
    /// Signed change of the resting size (Kalshi `delta`); `<= 0` after applying removes.
    Increment(f64),
}

/// One level change of a delta frame (native venue units).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LevelChange {
    /// Book side.
    pub side: BookSide,
    /// Native price.
    pub price: f64,
    /// Size update.
    pub size: SizeUpdate,
}

/// Sizes at or below this are treated as an empty level.
const EMPTY_SIZE: f64 = 1e-12;

/// Local L2 book of one instrument.
#[derive(Debug, Clone)]
pub struct LocalBook {
    venue: &'static str,
    rule: TickRule,
    bids: BTreeMap<i64, (f64, f64)>,
    asks: BTreeMap<i64, (f64, f64)>,
}

impl LocalBook {
    /// Empty book on a tick grid.
    #[must_use]
    pub fn new(venue: &'static str, rule: TickRule) -> Self {
        Self {
            venue,
            rule,
            bids: BTreeMap::new(),
            asks: BTreeMap::new(),
        }
    }

    /// Current tick rule.
    #[must_use]
    pub fn rule(&self) -> TickRule {
        self.rule
    }

    /// Changes the tick grid (e.g. Polymarket `tick_size_change`). Existing levels are
    /// re-keyed; a level that is off the new grid rejects the change.
    pub fn set_rule(&mut self, rule: TickRule) -> Result<(), StreamError> {
        rule.validate(self.venue)?;
        let rekey = |side: &BTreeMap<i64, (f64, f64)>| {
            side.values()
                .map(|&(p, s)| rule.ticks(p).map(|t| (t, (p, s))))
                .collect::<Option<BTreeMap<_, _>>>()
        };
        let (Some(bids), Some(asks)) = (rekey(&self.bids), rekey(&self.asks)) else {
            return Err(StreamError::OffTick { venue: self.venue });
        };
        self.rule = rule;
        self.bids = bids;
        self.asks = asks;
        Ok(())
    }

    /// Empties the book and installs a new tick grid (before a full snapshot).
    pub fn reset(&mut self, rule: TickRule) -> Result<(), StreamError> {
        rule.validate(self.venue)?;
        self.rule = rule;
        self.clear();
        Ok(())
    }

    fn key(&self, price: f64) -> Result<i64, StreamError> {
        self.rule
            .ticks(price)
            .ok_or(StreamError::OffTick { venue: self.venue })
    }

    /// Replaces both sides atomically (a full venue snapshot, native units). Zero sizes
    /// are skipped; a duplicate price keeps the last size.
    pub fn replace(&mut self, bids: &[(f64, f64)], asks: &[(f64, f64)]) -> Result<(), StreamError> {
        let build = |levels: &[(f64, f64)]| -> Result<BTreeMap<i64, (f64, f64)>, StreamError> {
            let mut side = BTreeMap::new();
            for &(price, size) in levels {
                if !(size.is_finite() && size >= 0.0) {
                    return Err(StreamError::protocol(self.venue, "invalid level size"));
                }
                let key = self.key(price)?;
                if size > EMPTY_SIZE {
                    side.insert(key, (price, size));
                } else {
                    side.remove(&key);
                }
            }
            Ok(side)
        };
        let new_bids = build(bids)?;
        let new_asks = build(asks)?;
        self.bids = new_bids;
        self.asks = new_asks;
        Ok(())
    }

    /// Checks that every change maps onto the grid, without applying anything.
    pub fn check(&self, changes: &[LevelChange]) -> Result<(), StreamError> {
        for c in changes {
            self.key(c.price)?;
            let v = match c.size {
                SizeUpdate::Absolute(v) | SizeUpdate::Increment(v) => v,
            };
            if !v.is_finite() || matches!(c.size, SizeUpdate::Absolute(s) if s < 0.0) {
                return Err(StreamError::protocol(self.venue, "invalid level size"));
            }
        }
        Ok(())
    }

    /// Applies one change and returns the resulting absolute native size (`0.0` when the
    /// level is now empty).
    pub fn apply(&mut self, change: &LevelChange) -> Result<f64, StreamError> {
        let key = self.key(change.price)?;
        let side = match change.side {
            BookSide::Bid => &mut self.bids,
            BookSide::Ask => &mut self.asks,
        };
        let new_size = match change.size {
            SizeUpdate::Absolute(s) => s,
            SizeUpdate::Increment(d) => side.get(&key).map_or(0.0, |&(_, s)| s) + d,
        };
        if new_size > EMPTY_SIZE {
            side.insert(key, (change.price, new_size));
            Ok(new_size)
        } else {
            side.remove(&key);
            Ok(0.0)
        }
    }

    /// Levels best first (bids strictly descending, asks strictly ascending), converted
    /// to per-coin prices and base sizes.
    #[must_use]
    pub fn levels(&self, units: Units) -> (Vec<BookLevel>, Vec<BookLevel>) {
        let level = |&(price, size): &(f64, f64)| BookLevel {
            price: units.price(price),
            size: units.size(size),
        };
        (
            self.bids.values().rev().map(level).collect(),
            self.asks.values().map(level).collect(),
        )
    }

    /// Best bid and ask native prices.
    #[must_use]
    pub fn top(&self) -> (Option<f64>, Option<f64>) {
        (
            self.bids.values().next_back().map(|l| l.0),
            self.asks.values().next().map(|l| l.0),
        )
    }

    /// Number of resting levels `(bids, asks)`.
    #[must_use]
    pub fn depth(&self) -> (usize, usize) {
        (self.bids.len(), self.asks.len())
    }

    /// Empties both sides.
    pub fn clear(&mut self) {
        self.bids.clear();
        self.asks.clear();
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used, clippy::float_cmp)]
    use super::*;

    fn change(side: BookSide, price: f64, size: SizeUpdate) -> LevelChange {
        LevelChange { side, price, size }
    }

    #[test]
    fn integer_ticks_order_levels_and_zero_removes() {
        let mut book = LocalBook::new("binance", TickRule::Fixed { tick: 0.1 });
        book.replace(&[(100.0, 1.0), (100.2, 2.0)], &[(100.3, 1.5), (100.5, 3.0)])
            .unwrap();
        let (bids, asks) = book.levels(Units::identity());
        assert_eq!(
            bids.iter().map(|l| l.price).collect::<Vec<_>>(),
            [100.2, 100.0]
        );
        assert_eq!(
            asks.iter().map(|l| l.price).collect::<Vec<_>>(),
            [100.3, 100.5]
        );
        let size = book
            .apply(&change(BookSide::Bid, 100.2, SizeUpdate::Absolute(0.0)))
            .unwrap();
        assert_eq!(size, 0.0);
        assert_eq!(book.depth(), (1, 2));
        assert_eq!(book.top(), (Some(100.0), Some(100.3)));
    }

    #[test]
    fn off_tick_frames_are_rejected_atomically() {
        let mut book = LocalBook::new("binance", TickRule::Fixed { tick: 0.1 });
        book.replace(&[(100.0, 1.0)], &[(100.1, 1.0)]).unwrap();
        let err = book.replace(&[(99.95, 1.0)], &[]).unwrap_err();
        assert!(matches!(err, StreamError::OffTick { venue: "binance" }));
        // The previous state is untouched.
        assert_eq!(book.depth(), (1, 1));
        let frame = [
            change(BookSide::Bid, 99.9, SizeUpdate::Absolute(1.0)),
            change(BookSide::Ask, 100.15, SizeUpdate::Absolute(1.0)),
        ];
        assert!(book.check(&frame).is_err());
    }

    #[test]
    fn increments_accumulate_and_empty_levels_disappear() {
        let mut book = LocalBook::new("kalshi", TickRule::Fixed { tick: 0.01 });
        book.replace(&[(0.45, 100.0)], &[]).unwrap();
        let s = book
            .apply(&change(BookSide::Bid, 0.45, SizeUpdate::Increment(-40.0)))
            .unwrap();
        assert_eq!(s, 60.0);
        let s = book
            .apply(&change(BookSide::Bid, 0.45, SizeUpdate::Increment(-60.0)))
            .unwrap();
        assert_eq!(s, 0.0);
        assert_eq!(book.depth(), (0, 0));
        let s = book
            .apply(&change(BookSide::Ask, 0.46, SizeUpdate::Increment(5.0)))
            .unwrap();
        assert_eq!(s, 5.0);
    }

    #[test]
    fn tick_changes_rekey_or_reject() {
        let mut book = LocalBook::new("polymarket", TickRule::Fixed { tick: 0.01 });
        book.replace(&[(0.45, 1.0)], &[(0.47, 1.0)]).unwrap();
        book.set_rule(TickRule::Fixed { tick: 0.001 }).unwrap();
        book.apply(&change(BookSide::Bid, 0.455, SizeUpdate::Absolute(2.0)))
            .unwrap();
        assert_eq!(book.depth(), (2, 1));
        // 0.455 is not on a 0.01 grid.
        assert!(book.set_rule(TickRule::Fixed { tick: 0.01 }).is_err());
        assert_eq!(book.rule(), TickRule::Fixed { tick: 0.001 });
    }

    #[test]
    fn lot_units_convert_published_levels() {
        let mut book = LocalBook::new("binance", TickRule::Fixed { tick: 0.000_000_1 });
        book.replace(&[(0.012_345_6, 2.0)], &[]).unwrap();
        let (bids, _) = book.levels(Units::new(1_000));
        assert_eq!(bids[0].price, 0.012_345_6 / 1_000.0);
        assert_eq!(bids[0].size, 2_000.0);
        book.clear();
        assert_eq!(book.depth(), (0, 0));
    }
}
