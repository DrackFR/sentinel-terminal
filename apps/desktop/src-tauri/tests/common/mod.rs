//! Shared synthetic fixtures for the SPEC-0006 integration tests (no real vendor data).
#![allow(dead_code, clippy::unwrap_used, clippy::expect_used)]

pub mod app;
pub mod fake_host;

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use arrow_array::RecordBatch;
use sentinel_core::{
    BookLevel, BookSide, DataHubTopic, Figi, FreshnessBadge, FundingRate, InstrumentKey,
    MarketTickEnvelope, MarketTickPayload, OrderBookDelta, OrderBookSnapshot, PerpStatsUpdate,
    ProviderId, QuoteSnapshot, StreamState, StreamStatusUpdate, TopicPolicy, TradeSide, TradeTick,
    VenueInstrumentKey,
};
use sentinel_desktop_lib::arrow_ipc::decode_stream;
use sentinel_desktop_lib::datahub::frame::decode_frame;
use sentinel_desktop_lib::datahub::loopback::synthetic_figi;
use sentinel_desktop_lib::datahub::{DataHubBroker, FrameHeaderDto, FrameSink, ManualClock};

/// 2026-01-01T00:00:00Z in Unix ns.
pub const T0: i64 = 1_767_225_600_000_000_000;
pub const MS: i64 = 1_000_000;
pub const SEC: i64 = 1_000_000_000;

pub fn figi(n: u32) -> Figi {
    synthetic_figi(n).unwrap()
}

pub fn provider(name: &str) -> ProviderId {
    ProviderId::new(name).unwrap()
}

pub fn venue(s: &str) -> VenueInstrumentKey {
    s.parse().unwrap()
}

pub fn env(
    topic: DataHubTopic,
    seq: u64,
    received_at_ns: i64,
    payload: MarketTickPayload,
) -> MarketTickEnvelope {
    MarketTickEnvelope {
        topic,
        sequence: seq,
        received_at_ns,
        freshness: FreshnessBadge::Live,
        source_provider: provider("synthetic"),
        payload,
    }
}

pub fn quote(f: &Figi, ts: i64, last: f64) -> MarketTickPayload {
    MarketTickPayload::Quote(QuoteSnapshot {
        figi: f.clone(),
        timestamp_ns: ts,
        bid: last - 0.01,
        ask: last + 0.01,
        last,
        bid_size: 1.0,
        ask_size: 1.0,
        volume: 10.0,
    })
}

pub fn delta(key: InstrumentKey, ts: i64, seq: u64, price: f64) -> MarketTickPayload {
    MarketTickPayload::BookDelta(OrderBookDelta {
        instrument: key,
        timestamp_ns: ts,
        sequence: seq,
        side: BookSide::Bid,
        price,
        size: 1.0,
    })
}

pub fn snapshot(key: InstrumentKey, ts: i64, seq: u64) -> MarketTickPayload {
    MarketTickPayload::BookSnapshot(OrderBookSnapshot {
        instrument: key,
        timestamp_ns: ts,
        sequence: seq,
        bids: vec![
            BookLevel {
                price: 0.4,
                size: 2.0,
            },
            BookLevel {
                price: 0.3,
                size: 1.0,
            },
        ],
        asks: vec![BookLevel {
            price: 0.6,
            size: 2.0,
        }],
    })
}

pub fn trade(key: InstrumentKey, ts: i64, price: f64) -> MarketTickPayload {
    MarketTickPayload::Trade(TradeTick {
        instrument: key,
        timestamp_ns: ts,
        price,
        size: 1.0,
        aggressor: TradeSide::Sell,
        is_liquidation: false,
        trade_id: Some("t-1".into()),
    })
}

pub fn stats(key: &VenueInstrumentKey, ts: i64, mark: f64) -> MarketTickPayload {
    MarketTickPayload::PerpStats(PerpStatsUpdate {
        instrument: key.clone(),
        timestamp_ns: ts,
        mark_price: Some(mark),
        index_price: Some(mark - 1.0),
        open_interest_base: None,
        funding: Some(FundingRate::normalize(0.0001, 3_600, None).unwrap()),
    })
}

pub fn status(key: InstrumentKey, state: StreamState) -> MarketTickPayload {
    MarketTickPayload::Status(StreamStatusUpdate {
        instrument: key,
        state,
        silent_for_ms: 0,
    })
}

/// Collects frames; `alive = false` simulates a reloaded WebView.
#[derive(Default)]
pub struct Collect {
    frames: Mutex<Vec<Vec<u8>>>,
    dead: AtomicBool,
}

impl Collect {
    pub fn new() -> Arc<Self> {
        Arc::new(Self::default())
    }

    pub fn kill(&self) {
        self.dead.store(true, Ordering::SeqCst);
    }

    pub fn raw(&self) -> Vec<Vec<u8>> {
        self.frames.lock().unwrap().clone()
    }

    pub fn take(&self) -> Vec<(FrameHeaderDto, Vec<RecordBatch>)> {
        let frames = std::mem::take(&mut *self.frames.lock().unwrap());
        frames
            .iter()
            .map(|f| {
                let (h, body) = decode_frame(f).unwrap();
                (h, decode_stream(body).unwrap())
            })
            .collect()
    }
}

impl FrameSink for Collect {
    fn send_frame(&self, frame: Vec<u8>) -> bool {
        if self.dead.load(Ordering::SeqCst) {
            return false;
        }
        self.frames.lock().unwrap().push(frame);
        true
    }
}

// SPEC-0006 A6 / A6.1: shared by tests/datahub_broker.rs and
// tests/datahub_base_request_pump.rs, so both overflow the replay cache the same way.

/// A broker whose book topics use a 32-entry ring, so a short burst overflows the replay
/// cache.
pub fn small_book_rig() -> (Arc<ManualClock>, DataHubBroker) {
    let clock = Arc::new(ManualClock::from_unix_ns(T0));
    let broker = DataHubBroker::with_policy_fn(clock.clone(), |topic| TopicPolicy {
        ring_capacity: 32,
        ..TopicPolicy::for_topic(topic)
    });
    (clock, broker)
}

/// Flushes a snapshot, then deltas until the replay cache of a 32-entry book ring has
/// overflowed; returns the last sequence used.
pub fn overflow_replay(
    broker: &DataHubBroker,
    topic: &DataHubTopic,
    key: &InstrumentKey,
    mut seq: u64,
) -> u64 {
    seq += 1;
    broker
        .accept(env(topic.clone(), seq, T0, snapshot(key.clone(), T0, seq)))
        .unwrap();
    broker.flush_tick();
    for _ in 0..9 {
        seq += 1;
        broker
            .accept(env(
                topic.clone(),
                seq,
                T0,
                delta(key.clone(), T0, seq, 0.5),
            ))
            .unwrap();
        broker.flush_tick();
    }
    seq
}
