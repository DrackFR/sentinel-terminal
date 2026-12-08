//! Bounded tick-coalescing ring of one DataHub topic (SPEC-0006 §4.2.2).
//!
//! Coalescing rules (frozen):
//!
//! - `Quote`, `PerpStats`, `Status`: last value wins within a window (one slot each).
//! - `Trade`: append; on overflow follow the topic's `drop_oldest`.
//! - `BookDelta`: append in arrival order, never coalesced.
//! - `BookSnapshot`: supersedes every pending book entry, so the ring holds at most one
//!   snapshot followed by the deltas that arrived after it.
//! - Resync (book rings): an overflow, or a `Status` whose state is `Stale`, `Resyncing`
//!   or `Closed`, drops the pending book entries and reports `resync`; deltas are then
//!   dropped (and counted) until the next snapshot.
//! - A new book ring starts awaiting its first snapshot. Subscriber joins on an active
//!   ring leave its continuity intact. The broker can also require a replacement
//!   snapshot when it cannot encode a drained book frame.
//! - Every push that discards the payload being pushed (an overflowing delta, a delta
//!   awaiting a snapshot, a newest-dropped trade, an unknown kind) reports `rejected`, so
//!   the broker can return an error to the producer.
//!
//! The ring is bounded twice: by `TopicPolicy::ring_capacity` entries and by an accounted
//! byte budget of `ring_capacity × ENTRY_BYTE_BUDGET` (stack size of each held payload
//! plus its heap strings and snapshot levels). Nothing in here allocates without bound.

use std::collections::VecDeque;
use std::mem::size_of;

use sentinel_core::{
    BookLevel, InstrumentKey, MarketTickPayload, OrderBookDelta, OrderBookSnapshot,
    PerpStatsUpdate, QuoteSnapshot, StreamState, StreamStatusUpdate, TopicPolicy, TradeTick,
};

/// Accounted bytes each ring entry may use on average (§5: ≤ 8 MB for 12 topics).
pub const ENTRY_BYTE_BUDGET: usize = 160;

/// Outcome of one [`CoalescingRing::push`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct PushOutcome {
    /// Entries discarded by this push (overflow, resync, or a delta awaiting a snapshot).
    pub dropped: u32,
    /// The book lost continuity: the subscriber must wait for the next snapshot.
    pub resync: bool,
    /// The payload being pushed was itself discarded (it is counted in `dropped`).
    /// Evicting an older entry to make room never sets this.
    pub rejected: bool,
}

impl PushOutcome {
    /// The pushed payload alone was discarded; continuity is unaffected.
    fn rejected_one(dropped: usize) -> Self {
        Self {
            dropped: saturating_u32(dropped),
            resync: false,
            rejected: true,
        }
    }
}

/// Everything pending in a ring, ready to be encoded, one field per payload kind.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Drained {
    pub book_snapshot: Option<OrderBookSnapshot>,
    pub book_deltas: Vec<OrderBookDelta>,
    pub trades: Vec<TradeTick>,
    pub quote: Option<QuoteSnapshot>,
    pub perp_stats: Option<PerpStatsUpdate>,
    pub status: Option<StreamStatusUpdate>,
}

impl Drained {
    /// `true` when no payload of any kind is pending.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.book_snapshot.is_none()
            && self.book_deltas.is_empty()
            && self.trades.is_empty()
            && self.quote.is_none()
            && self.perp_stats.is_none()
            && self.status.is_none()
    }
}

/// Bounded coalescing ring of one topic.
#[derive(Debug)]
pub struct CoalescingRing {
    capacity: usize,
    max_bytes: usize,
    drop_oldest: bool,
    is_book: bool,
    snapshot: Option<OrderBookSnapshot>,
    deltas: VecDeque<OrderBookDelta>,
    trades: VecDeque<TradeTick>,
    quote: Option<QuoteSnapshot>,
    perp_stats: Option<PerpStatsUpdate>,
    status: Option<StreamStatusUpdate>,
    bytes: usize,
    awaiting_snapshot: bool,
}

/// Accounted byte budget of a ring created for `policy`.
#[must_use]
pub const fn ring_budget_bytes(policy: &TopicPolicy) -> usize {
    policy.ring_capacity.saturating_mul(ENTRY_BYTE_BUDGET)
}

fn key_heap(key: &InstrumentKey) -> usize {
    match key {
        InstrumentKey::Figi(f) => f.as_str().len(),
        InstrumentKey::Venue(v) => v.venue.as_str().len() + v.symbol.as_str().len(),
    }
}

fn delta_bytes(d: &OrderBookDelta) -> usize {
    size_of::<OrderBookDelta>() + key_heap(&d.instrument)
}

fn trade_bytes(t: &TradeTick) -> usize {
    size_of::<TradeTick>() + key_heap(&t.instrument) + t.trade_id.as_ref().map_or(0, String::len)
}

fn snapshot_bytes(s: &OrderBookSnapshot) -> usize {
    size_of::<OrderBookSnapshot>()
        + key_heap(&s.instrument)
        + (s.bids.len() + s.asks.len()).saturating_mul(size_of::<BookLevel>())
}

fn quote_bytes(q: &QuoteSnapshot) -> usize {
    size_of::<QuoteSnapshot>() + q.figi.as_str().len()
}

fn stats_bytes(p: &PerpStatsUpdate) -> usize {
    size_of::<PerpStatsUpdate>()
        + p.instrument.venue.as_str().len()
        + p.instrument.symbol.as_str().len()
}

fn status_bytes(s: &StreamStatusUpdate) -> usize {
    size_of::<StreamStatusUpdate>() + key_heap(&s.instrument)
}

fn saturating_u32(n: usize) -> u32 {
    u32::try_from(n).unwrap_or(u32::MAX)
}

impl CoalescingRing {
    /// A ring sized by `policy` (`is_book` = `market:book`, `prediction:book`, `perp:book`).
    #[must_use]
    pub fn new(policy: &TopicPolicy, is_book: bool) -> Self {
        Self {
            capacity: policy.ring_capacity.max(1),
            max_bytes: ring_budget_bytes(policy).max(ENTRY_BYTE_BUDGET),
            drop_oldest: policy.drop_oldest,
            is_book,
            snapshot: None,
            deltas: VecDeque::new(),
            trades: VecDeque::new(),
            quote: None,
            perp_stats: None,
            status: None,
            bytes: 0,
            awaiting_snapshot: is_book,
        }
    }

    /// Entries currently held.
    #[must_use]
    pub fn len(&self) -> usize {
        usize::from(self.snapshot.is_some())
            + self.deltas.len()
            + self.trades.len()
            + usize::from(self.quote.is_some())
            + usize::from(self.perp_stats.is_some())
            + usize::from(self.status.is_some())
    }

    /// `true` when nothing is pending.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Accounted bytes currently held.
    #[must_use]
    pub const fn bytes(&self) -> usize {
        self.bytes
    }

    /// Accounted byte ceiling of this ring.
    #[must_use]
    pub const fn max_bytes(&self) -> usize {
        self.max_bytes
    }

    /// `true` while a book ring drops deltas until the next snapshot.
    #[must_use]
    pub const fn awaiting_snapshot(&self) -> bool {
        self.awaiting_snapshot
    }

    pub(super) const fn has_snapshot(&self) -> bool {
        self.snapshot.is_some()
    }

    pub(super) fn require_snapshot(&mut self) -> PushOutcome {
        self.resync(false)
    }

    fn fits(&self, extra_entries: usize, extra_bytes: usize) -> bool {
        self.len() + extra_entries <= self.capacity && self.bytes + extra_bytes <= self.max_bytes
    }

    /// Account for a coalescing slot after replacing its old value, if present.
    fn bytes_with_slot(&self, old_bytes: Option<usize>, new_bytes: usize) -> Option<usize> {
        if old_bytes.is_none() && self.len() >= self.capacity {
            return None;
        }
        let retained = self.bytes - old_bytes.unwrap_or(0);
        retained
            .checked_add(new_bytes)
            .filter(|&b| b <= self.max_bytes)
    }

    /// Drops every pending book entry; returns how many were discarded.
    fn clear_book(&mut self) -> usize {
        let mut n = self.deltas.len();
        for d in self.deltas.drain(..) {
            self.bytes = self.bytes.saturating_sub(delta_bytes(&d));
        }
        if let Some(s) = self.snapshot.take() {
            self.bytes = self.bytes.saturating_sub(snapshot_bytes(&s));
            n += 1;
        }
        n
    }

    /// Drops the pending book and waits for a snapshot. `incoming_dropped` = the payload
    /// being pushed was discarded too (an overflowing delta).
    fn resync(&mut self, incoming_dropped: bool) -> PushOutcome {
        let cleared = self.clear_book();
        self.awaiting_snapshot = true;
        PushOutcome {
            dropped: saturating_u32(cleared + usize::from(incoming_dropped)),
            resync: true,
            rejected: incoming_dropped,
        }
    }

    /// Adds one payload under the coalescing rules.
    pub fn push(&mut self, payload: MarketTickPayload) -> PushOutcome {
        match payload {
            MarketTickPayload::Quote(q) => {
                let Some(bytes) =
                    self.bytes_with_slot(self.quote.as_ref().map(quote_bytes), quote_bytes(&q))
                else {
                    return PushOutcome::rejected_one(1);
                };
                self.quote = Some(q);
                self.bytes = bytes;
                PushOutcome::default()
            }
            MarketTickPayload::PerpStats(p) => {
                let Some(bytes) = self
                    .bytes_with_slot(self.perp_stats.as_ref().map(stats_bytes), stats_bytes(&p))
                else {
                    return PushOutcome::rejected_one(1);
                };
                self.perp_stats = Some(p);
                self.bytes = bytes;
                PushOutcome::default()
            }
            MarketTickPayload::Status(s) => self.push_status(s),
            MarketTickPayload::Trade(t) => self.push_trade(t),
            MarketTickPayload::BookDelta(d) => self.push_delta(d),
            MarketTickPayload::BookSnapshot(s) => self.push_snapshot(s),
            // `MarketTickPayload` is `#[non_exhaustive]`: an unknown kind is dropped and counted.
            _ => PushOutcome::rejected_one(1),
        }
    }

    fn push_status(&mut self, status: StreamStatusUpdate) -> PushOutcome {
        let old_bytes = self.status.as_ref().map(status_bytes);
        let new_bytes = status_bytes(&status);
        let mut bytes = self.bytes_with_slot(old_bytes, new_bytes);
        let mut outcome = PushOutcome::default();
        let breaks_book = matches!(
            status.state,
            StreamState::Stale | StreamState::Resyncing | StreamState::Closed
        );
        if self.is_book && (breaks_book || bytes.is_none()) {
            outcome = self.require_snapshot();
            bytes = self.bytes_with_slot(old_bytes, new_bytes);
        }
        if let Some(bytes) = bytes {
            self.status = Some(status);
            self.bytes = bytes;
        } else {
            outcome.dropped = outcome.dropped.saturating_add(1);
            outcome.rejected = true;
        }
        outcome
    }

    fn push_trade(&mut self, t: TradeTick) -> PushOutcome {
        let b = trade_bytes(&t);
        let mut dropped = 0_usize;
        if !self.fits(1, b) {
            if !self.drop_oldest {
                return PushOutcome::rejected_one(1);
            }
            while !self.fits(1, b) {
                let Some(old) = self.trades.pop_front() else {
                    // A single trade larger than the whole budget: drop it.
                    return PushOutcome::rejected_one(dropped + 1);
                };
                self.bytes = self.bytes.saturating_sub(trade_bytes(&old));
                dropped += 1;
            }
        }
        self.bytes += b;
        self.trades.push_back(t);
        PushOutcome {
            dropped: saturating_u32(dropped),
            ..PushOutcome::default()
        }
    }

    fn push_delta(&mut self, d: OrderBookDelta) -> PushOutcome {
        if self.awaiting_snapshot {
            return PushOutcome::rejected_one(1);
        }
        let b = delta_bytes(&d);
        if !self.fits(1, b) {
            if self.is_book || !self.drop_oldest {
                // Book topics never coalesce deltas silently: overflow forces a resync.
                return self.resync(true);
            }
            let mut dropped = 0_usize;
            while !self.fits(1, b) {
                let Some(old) = self.deltas.pop_front() else {
                    return PushOutcome::rejected_one(dropped + 1);
                };
                self.bytes = self.bytes.saturating_sub(delta_bytes(&old));
                dropped += 1;
            }
            self.bytes += b;
            self.deltas.push_back(d);
            return PushOutcome {
                dropped: saturating_u32(dropped),
                ..PushOutcome::default()
            };
        }
        self.bytes += b;
        self.deltas.push_back(d);
        PushOutcome::default()
    }

    fn push_snapshot(&mut self, s: OrderBookSnapshot) -> PushOutcome {
        // Supersedes every pending book entry (not an overflow, so not counted as dropped).
        let _ = self.clear_book();
        let b = snapshot_bytes(&s);
        if !self.fits(1, b) {
            // Even an empty book cannot hold this snapshot: stay in resync.
            self.awaiting_snapshot = true;
            return PushOutcome {
                dropped: 1,
                resync: self.is_book,
                rejected: true,
            };
        }
        self.bytes += b;
        self.snapshot = Some(s);
        self.awaiting_snapshot = false;
        PushOutcome::default()
    }

    /// Takes everything pending, leaving the ring empty (the resync state is kept).
    pub fn drain(&mut self) -> Drained {
        self.bytes = 0;
        Drained {
            book_snapshot: self.snapshot.take(),
            book_deltas: Vec::from(std::mem::take(&mut self.deltas)),
            trades: Vec::from(std::mem::take(&mut self.trades)),
            quote: self.quote.take(),
            perp_stats: self.perp_stats.take(),
            status: self.status.take(),
        }
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]
    use super::*;
    use sentinel_core::{BookSide, DataHubTopic, Figi, TradeSide, VenueInstrumentKey};

    fn figi() -> Figi {
        Figi::parse("BBG000B9XRY4").unwrap()
    }

    fn book_policy() -> TopicPolicy {
        TopicPolicy::for_topic(&DataHubTopic::MarketBook(figi()))
    }

    fn delta(seq: u64) -> MarketTickPayload {
        MarketTickPayload::BookDelta(OrderBookDelta {
            instrument: InstrumentKey::Figi(figi()),
            timestamp_ns: 1,
            sequence: seq,
            side: BookSide::Bid,
            price: 10.0,
            size: 1.0,
        })
    }

    fn snapshot(seq: u64) -> MarketTickPayload {
        MarketTickPayload::BookSnapshot(OrderBookSnapshot {
            instrument: InstrumentKey::Figi(figi()),
            timestamp_ns: 1,
            sequence: seq,
            bids: vec![BookLevel {
                price: 10.0,
                size: 1.0,
            }],
            asks: vec![BookLevel {
                price: 11.0,
                size: 1.0,
            }],
        })
    }

    fn trade(price: f64) -> MarketTickPayload {
        MarketTickPayload::Trade(TradeTick {
            instrument: InstrumentKey::Figi(figi()),
            timestamp_ns: 1,
            price,
            size: 1.0,
            aggressor: TradeSide::Buy,
            is_liquidation: false,
            trade_id: None,
        })
    }

    fn status(state: StreamState) -> MarketTickPayload {
        MarketTickPayload::Status(StreamStatusUpdate {
            instrument: InstrumentKey::Figi(figi()),
            state,
            silent_for_ms: 0,
        })
    }

    fn quote() -> MarketTickPayload {
        MarketTickPayload::Quote(QuoteSnapshot {
            figi: figi(),
            timestamp_ns: 1,
            bid: 9.0,
            ask: 11.0,
            last: 10.0,
            bid_size: 1.0,
            ask_size: 1.0,
            volume: 2.0,
        })
    }

    fn stats() -> MarketTickPayload {
        MarketTickPayload::PerpStats(PerpStatsUpdate {
            instrument: "venue-a:BTC-PERP".parse::<VenueInstrumentKey>().unwrap(),
            timestamp_ns: 1,
            mark_price: Some(10.0),
            index_price: None,
            open_interest_base: None,
            funding: None,
        })
    }

    #[test]
    fn deltas_are_never_coalesced_and_a_snapshot_supersedes_them() {
        let mut ring = CoalescingRing::new(&book_policy(), true);
        assert!(ring.push(delta(0)).rejected);
        ring.push(snapshot(0));
        ring.drain();
        for seq in 1..=3 {
            assert_eq!(ring.push(delta(seq)), PushOutcome::default());
        }
        assert_eq!(ring.len(), 3);
        assert_eq!(ring.push(snapshot(4)), PushOutcome::default());
        ring.push(delta(5));
        let drained = ring.drain();
        assert_eq!(drained.book_snapshot.map(|s| s.sequence), Some(4));
        assert_eq!(
            drained
                .book_deltas
                .iter()
                .map(|d| d.sequence)
                .collect::<Vec<_>>(),
            vec![5]
        );
        assert!(ring.is_empty());
        assert_eq!(ring.bytes(), 0);
    }

    #[test]
    fn book_overflow_resyncs_and_waits_for_a_snapshot() {
        let policy = TopicPolicy {
            ring_capacity: 4,
            ..book_policy()
        };
        let mut ring = CoalescingRing::new(&policy, true);
        ring.push(snapshot(0));
        ring.drain();
        for seq in 1..=4 {
            assert_eq!(ring.push(delta(seq)), PushOutcome::default());
        }
        let out = ring.push(delta(5));
        assert_eq!(
            out,
            PushOutcome {
                dropped: 5,
                resync: true,
                rejected: true,
            }
        );
        assert!(ring.is_empty());
        assert!(ring.awaiting_snapshot());
        assert_eq!(
            ring.push(delta(6)),
            PushOutcome {
                dropped: 1,
                resync: false,
                rejected: true,
            }
        );
        assert_eq!(ring.push(snapshot(7)), PushOutcome::default());
        assert!(!ring.awaiting_snapshot());
    }

    #[test]
    fn breaking_status_resyncs_a_book_but_not_a_trade_ring() {
        let mut book = CoalescingRing::new(&book_policy(), true);
        book.push(snapshot(0));
        book.drain();
        book.push(delta(1));
        let out = book.push(status(StreamState::Resyncing));
        assert!(out.resync);
        assert_eq!(out.dropped, 1);
        let mut trades = CoalescingRing::new(&TopicPolicy::default(), false);
        trades.push(trade(1.0));
        assert_eq!(
            trades.push(status(StreamState::Stale)),
            PushOutcome::default()
        );
        assert_eq!(book.push(status(StreamState::Live)), PushOutcome::default());
    }

    #[test]
    fn trades_drop_oldest_and_last_value_slots_coalesce() {
        let policy = TopicPolicy {
            ring_capacity: 3,
            ..TopicPolicy::default()
        };
        let mut ring = CoalescingRing::new(&policy, false);
        for p in 1..=3 {
            ring.push(trade(f64::from(p)));
        }
        let evicted = ring.push(trade(4.0));
        assert_eq!(evicted.dropped, 1);
        assert!(
            !evicted.rejected,
            "evicting the oldest still takes the new trade"
        );
        let drained = ring.drain();
        assert_eq!(
            drained.trades.iter().map(|t| t.price).collect::<Vec<_>>(),
            vec![2.0, 3.0, 4.0]
        );
        let mut slots = CoalescingRing::new(&TopicPolicy::default(), false);
        slots.push(status(StreamState::Live));
        slots.push(status(StreamState::Stale));
        assert_eq!(slots.len(), 1);
        assert_eq!(
            slots.drain().status.map(|s| s.state),
            Some(StreamState::Stale)
        );
    }

    #[test]
    fn trades_drop_newest_when_policy_keeps_oldest() {
        let policy = TopicPolicy {
            ring_capacity: 2,
            drop_oldest: false,
            ..TopicPolicy::default()
        };
        let mut ring = CoalescingRing::new(&policy, false);
        ring.push(trade(1.0));
        ring.push(trade(2.0));
        assert_eq!(
            ring.push(trade(3.0)),
            PushOutcome {
                dropped: 1,
                resync: false,
                rejected: true,
            }
        );
        assert_eq!(
            ring.drain()
                .trades
                .iter()
                .map(|t| t.price)
                .collect::<Vec<_>>(),
            vec![1.0, 2.0]
        );
    }

    #[test]
    fn coalescing_slots_respect_capacity_and_can_replace_at_capacity() {
        let policy = TopicPolicy {
            ring_capacity: 4,
            ..TopicPolicy::default()
        };
        for slot in [quote(), stats(), status(StreamState::Live)] {
            let mut ring = CoalescingRing::new(&policy, false);
            for _ in 0..policy.ring_capacity {
                assert_eq!(ring.push(trade(1.0)), PushOutcome::default());
            }
            let full_bytes = ring.bytes();
            assert_eq!(ring.push(slot.clone()), PushOutcome::rejected_one(1));
            assert_eq!(ring.len(), policy.ring_capacity);
            assert_eq!(ring.bytes(), full_bytes);

            ring.drain();
            assert_eq!(ring.push(slot.clone()), PushOutcome::default());
            for _ in 1..policy.ring_capacity {
                assert_eq!(ring.push(trade(1.0)), PushOutcome::default());
            }
            let full_bytes = ring.bytes();
            assert_eq!(ring.push(slot), PushOutcome::default());
            assert_eq!(ring.len(), policy.ring_capacity);
            assert_eq!(ring.bytes(), full_bytes);
        }
    }

    #[test]
    fn coalescing_slots_respect_byte_budget_with_entries_to_spare() {
        let policy = TopicPolicy {
            ring_capacity: 2,
            ..TopicPolicy::default()
        };
        let mut ring = CoalescingRing::new(&policy, false);
        let MarketTickPayload::Trade(mut large_trade) = trade(1.0) else {
            unreachable!();
        };
        large_trade.trade_id = Some("x".repeat(ring.max_bytes() - trade_bytes(&large_trade)));
        assert_eq!(
            ring.push(MarketTickPayload::Trade(large_trade)),
            PushOutcome::default()
        );

        for slot in [quote(), stats(), status(StreamState::Live)] {
            assert_eq!(ring.push(slot), PushOutcome::rejected_one(1));
            assert_eq!(ring.len(), 1);
            assert_eq!(ring.bytes(), ring.max_bytes());
        }
    }

    #[test]
    fn book_status_overflow_keeps_status_and_requires_another_snapshot() {
        let policy = TopicPolicy {
            ring_capacity: 2,
            ..book_policy()
        };
        let mut ring = CoalescingRing::new(&policy, true);
        assert_eq!(ring.push(snapshot(1)), PushOutcome::default());
        assert_eq!(ring.push(delta(2)), PushOutcome::default());
        let outcome = ring.push(status(StreamState::Live));
        assert!(outcome.resync);
        assert!(!outcome.rejected);
        assert_eq!(outcome.dropped, 2);
        assert!(ring.awaiting_snapshot());
        assert_eq!(ring.len(), 1);
        let drained = ring.drain();
        assert_eq!(drained.status.unwrap().state, StreamState::Live);
        assert!(drained.book_snapshot.is_none());
        assert!(drained.book_deltas.is_empty());
    }

    #[test]
    fn byte_budget_bounds_the_ring() {
        let mut ring = CoalescingRing::new(&book_policy(), true);
        ring.push(snapshot(0));
        ring.drain();
        let mut accepted = 0_u64;
        for seq in 1..=10_000 {
            let out = ring.push(delta(seq));
            if out.resync {
                break;
            }
            accepted += 1;
            assert!(ring.bytes() <= ring.max_bytes());
        }
        assert!(accepted <= 4096);
        assert_eq!(ring.max_bytes(), 4096 * ENTRY_BYTE_BUDGET);
    }

    #[test]
    fn zero_capacity_still_allocates_one_entry_of_budget() {
        let policy = TopicPolicy {
            ring_capacity: 0,
            ..TopicPolicy::default()
        };
        let mut ring = CoalescingRing::new(&policy, false);
        assert_eq!(ring.max_bytes(), ENTRY_BYTE_BUDGET);
        assert_eq!(ring.push(quote()), PushOutcome::default());
        assert_eq!(
            ring.push(status(StreamState::Live)),
            PushOutcome::rejected_one(1)
        );
    }
}
