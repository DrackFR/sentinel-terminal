//! Deterministic synthetic producer (SPEC-0006 §4.1): quotes and book deltas for tests,
//! benches and `cfg(debug_assertions)` dev mode. It is never active in release builds and
//! it emits only synthetic FIGIs (`SNGLP…`), never real instruments or vendor data.

use sentinel_core::{
    BookLevel, BookSide, CoreError, DataHubPublisher, DataHubTopic, Figi, FreshnessBadge,
    InstrumentKey, MarketTickEnvelope, MarketTickPayload, OrderBookDelta, OrderBookSnapshot,
    ProviderId, QuoteSnapshot,
};

/// Provider id stamped on every loopback envelope.
pub const LOOPBACK_PROVIDER: &str = "loopback";

/// Venue-event delay applied to synthetic payloads (well inside the live window).
const EVENT_LAG_NS: i64 = 1_000_000;

/// Deterministic producer cycling over its quote and book topics.
#[derive(Debug, Clone)]
pub struct LoopbackProducer {
    provider: ProviderId,
    quotes: Vec<Figi>,
    books: Vec<Figi>,
    cursor: usize,
    sequence: u64,
    rng: u64,
}

impl LoopbackProducer {
    /// A producer over the given synthetic FIGIs (quote topics, then book topics).
    ///
    /// # Errors
    ///
    /// [`CoreError::InvalidTopicPolicy`] when both lists are empty.
    pub fn new(quotes: Vec<Figi>, books: Vec<Figi>) -> Result<Self, CoreError> {
        if quotes.is_empty() && books.is_empty() {
            return Err(CoreError::InvalidTopicPolicy(
                "loopback producer needs at least one topic".into(),
            ));
        }
        Ok(Self {
            provider: ProviderId::new(LOOPBACK_PROVIDER)?,
            quotes,
            books,
            cursor: 0,
            sequence: 0,
            rng: 0x9E37_79B9_7F4A_7C15,
        })
    }

    /// The bench/dev set: 6 `market:quote` + 6 `market:book` topics (12 canonical topics).
    ///
    /// # Errors
    ///
    /// Only if synthetic FIGI generation fails (never for these indices).
    pub fn standard() -> Result<Self, CoreError> {
        let quotes = (1..=6).map(synthetic_figi).collect::<Result<Vec<_>, _>>()?;
        let books = (7..=12)
            .map(synthetic_figi)
            .collect::<Result<Vec<_>, _>>()?;
        Self::new(quotes, books)
    }

    /// Every topic this producer publishes on (quotes first).
    #[must_use]
    pub fn topics(&self) -> Vec<DataHubTopic> {
        self.quotes
            .iter()
            .cloned()
            .map(DataHubTopic::MarketQuote)
            .chain(self.books.iter().cloned().map(DataHubTopic::MarketBook))
            .collect()
    }

    fn next_rand(&mut self) -> u64 {
        // xorshift64*: deterministic, no external RNG crate.
        let mut x = self.rng;
        x ^= x >> 12;
        x ^= x << 25;
        x ^= x >> 27;
        self.rng = x;
        x.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }

    fn jitter(&mut self) -> f64 {
        // Integer steps of 0.01 in [-0.50, 0.50]: exact and finite.
        let step = i32::try_from(self.next_rand() % 101).unwrap_or(0) - 50;
        f64::from(step) / 100.0
    }

    fn envelope(
        &mut self,
        topic: DataHubTopic,
        now_ns: i64,
        payload: MarketTickPayload,
    ) -> MarketTickEnvelope {
        self.sequence += 1;
        MarketTickEnvelope {
            topic,
            sequence: self.sequence,
            received_at_ns: now_ns,
            freshness: FreshnessBadge::Live,
            source_provider: self.provider.clone(),
            payload,
        }
    }

    /// One snapshot per book topic (publish first so deltas have a base).
    pub fn initial_snapshots(&mut self, now_ns: i64) -> Vec<MarketTickEnvelope> {
        let books = self.books.clone();
        books
            .into_iter()
            .map(|figi| {
                let seq = self.sequence + 1;
                let payload = MarketTickPayload::BookSnapshot(OrderBookSnapshot {
                    instrument: InstrumentKey::Figi(figi.clone()),
                    timestamp_ns: now_ns - EVENT_LAG_NS,
                    sequence: seq,
                    bids: (0..10)
                        .map(|i| BookLevel {
                            price: 100.0 - f64::from(i),
                            size: 10.0 + f64::from(i),
                        })
                        .collect(),
                    asks: (0..10)
                        .map(|i| BookLevel {
                            price: 101.0 + f64::from(i),
                            size: 10.0 + f64::from(i),
                        })
                        .collect(),
                });
                self.envelope(DataHubTopic::MarketBook(figi), now_ns, payload)
            })
            .collect()
    }

    /// Next envelope in round-robin order over all topics (quotes first, then books).
    pub fn next_envelope(&mut self, now_ns: i64) -> MarketTickEnvelope {
        let total = self.quotes.len() + self.books.len();
        // `new` guarantees `total > 0`, so the modulo keeps the index in range.
        let index = self.cursor % total.max(1);
        self.cursor = self.cursor.wrapping_add(1);
        let event_ns = now_ns - EVENT_LAG_NS;
        let mid = 100.0 + self.jitter();
        let (is_quote, figi) = match self.quotes.get(index) {
            Some(figi) => (true, figi.clone()),
            None => (
                false,
                self.books[(index - self.quotes.len()) % self.books.len().max(1)].clone(),
            ),
        };
        if is_quote {
            let payload = MarketTickPayload::Quote(QuoteSnapshot {
                figi: figi.clone(),
                timestamp_ns: event_ns,
                bid: mid - 0.01,
                ask: mid + 0.01,
                last: mid,
                bid_size: 100.0,
                ask_size: 100.0,
                volume: 1_000.0,
            });
            return self.envelope(DataHubTopic::MarketQuote(figi), now_ns, payload);
        }
        let side = if self.next_rand().is_multiple_of(2) {
            BookSide::Bid
        } else {
            BookSide::Ask
        };
        let seq = self.sequence + 1;
        let payload = MarketTickPayload::BookDelta(OrderBookDelta {
            instrument: InstrumentKey::Figi(figi.clone()),
            timestamp_ns: event_ns,
            sequence: seq,
            side,
            price: mid,
            size: f64::from(u32::try_from(self.next_rand() % 50).unwrap_or(0)),
        });
        self.envelope(DataHubTopic::MarketBook(figi), now_ns, payload)
    }

    /// Publishes `n` envelopes through any generic producer seam.
    ///
    /// # Errors
    ///
    /// The first publish error.
    pub async fn publish_n<P: DataHubPublisher>(
        &mut self,
        publisher: &P,
        n: usize,
        now_ns: i64,
    ) -> Result<(), CoreError> {
        for _ in 0..n {
            publisher.publish(self.next_envelope(now_ns)).await?;
        }
        Ok(())
    }
}

/// Sends periodic bases so a book panel can open after the dev producer starts.
///
/// The 1 s re-snapshot is far more frequent than a real producer's (the SPEC-0007 periodic
/// snapshot is once a minute), so in dev it hides how long a late-joining or resyncing book
/// panel waits for a base (issue #32). Once #32 settles a contracted maximum snapshot interval, use it
/// here.
#[cfg(debug_assertions)]
pub(crate) async fn run_dev_feed(broker: super::DataHubBroker) {
    use super::clock::{to_ns, SystemClock, WallClock};
    use std::time::Duration;
    use tokio::time::{interval, MissedTickBehavior};

    let Ok(mut producer) = LoopbackProducer::standard() else {
        return;
    };
    let publisher = broker.publisher();
    let now = || to_ns(SystemClock.now());
    let mut snapshots = interval(Duration::from_millis(1_000));
    snapshots.set_missed_tick_behavior(MissedTickBehavior::Skip);
    let mut ticks = interval(Duration::from_millis(2));
    ticks.set_missed_tick_behavior(MissedTickBehavior::Skip);
    while !broker.is_closed() {
        tokio::select! {
            biased;
            _ = snapshots.tick() => {
                for envelope in producer.initial_snapshots(now()) {
                    let _ = publisher.publish(envelope).await;
                }
            }
            _ = ticks.tick() => {
                let _ = publisher.publish(producer.next_envelope(now())).await;
            }
        }
    }
}

/// Synthetic, check-digit-valid FIGI `SNGLP<6 digits><check>` (never a real instrument).
///
/// # Errors
///
/// [`CoreError::InvalidIdentifier`] if no check digit validates (cannot happen).
pub fn synthetic_figi(index: u32) -> Result<Figi, CoreError> {
    let stem = format!("SNGLP{:06}", index % 1_000_000);
    let mut last = None;
    for check in 0..=9 {
        match Figi::parse(&format!("{stem}{check}")) {
            Ok(figi) => return Ok(figi),
            Err(e) => last = Some(e),
        }
    }
    Err(last.unwrap_or(CoreError::InvalidTopic(stem)))
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]
    use super::*;

    #[test]
    fn synthetic_figis_are_valid_and_distinct() {
        let a = synthetic_figi(1).unwrap();
        let b = synthetic_figi(2).unwrap();
        assert_ne!(a, b);
        assert!(a.as_str().starts_with("SNGLP"));
    }

    #[test]
    fn standard_set_has_twelve_topics_and_valid_envelopes() {
        let mut p = LoopbackProducer::standard().unwrap();
        assert_eq!(p.topics().len(), 12);
        for env in p.initial_snapshots(1_000_000_000) {
            env.validate().unwrap();
        }
        let mut last = 0;
        for _ in 0..100 {
            let env = p.next_envelope(1_000_000_000);
            env.validate().unwrap();
            assert!(env.sequence > last);
            last = env.sequence;
        }
    }

    #[test]
    fn output_is_deterministic() {
        let mut a = LoopbackProducer::standard().unwrap();
        let mut b = LoopbackProducer::standard().unwrap();
        for _ in 0..50 {
            assert_eq!(a.next_envelope(7), b.next_envelope(7));
        }
    }

    #[cfg(debug_assertions)]
    #[tokio::test(start_paused = true)]
    async fn dev_feed_supplies_a_snapshot_to_a_panel_opened_after_startup() {
        use crate::datahub::{
            decode_frame, DataHubBroker, FrameHeaderDto, FrameKindDto, FrameSink, FreshnessCodeDto,
        };
        use std::sync::{Arc, Mutex};
        use std::time::Duration;

        #[derive(Default)]
        struct Sink(Mutex<Vec<FrameHeaderDto>>);
        impl FrameSink for Sink {
            fn send_frame(&self, frame: Vec<u8>) -> bool {
                self.0.lock().unwrap().push(decode_frame(&frame).unwrap().0);
                true
            }
        }

        let broker = DataHubBroker::default();
        let task = tokio::spawn(run_dev_feed(broker.clone()));
        tokio::time::sleep(Duration::from_millis(100)).await;
        assert!(broker.stats().published > 0);
        let topic = DataHubTopic::MarketBook(synthetic_figi(7).unwrap());
        let sink = Arc::new(Sink::default());
        broker
            .subscribe_topic(&topic.to_string(), sink.clone())
            .unwrap();
        assert!(sink.0.lock().unwrap()[0].resync_required);
        tokio::time::sleep(Duration::from_millis(950)).await;
        broker.flush_tick();
        broker.close();
        task.await.unwrap();
        let frames = sink.0.lock().unwrap();
        assert_eq!(frames[1].kind, FrameKindDto::BookSnapshot);
        assert_eq!(frames[1].code, FreshnessCodeDto::A);
        assert!(!frames[1].resync_required);
        assert!(frames[1].rows > 0);
    }
}
