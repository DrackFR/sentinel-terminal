//! SPEC-0006 §7: broker topic/payload validation, producer seams, coalescing, resync and
//! frame output (ManualClock, synthetic data only).
#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Arc;

use arrow_schema::Schema;
use common::*;
use sentinel_core::{
    orderbook_delta_arrow_schema, orderbook_snapshot_arrow_schema, perp_stats_arrow_schema,
    quote_snapshot_arrow_schema, stream_status_arrow_schema, trade_tick_arrow_schema, BookLevel,
    CoreError, DataHubPublisher, DataHubSubscriber, DataHubTopic, FreshnessBadge, InstrumentKey,
    MarketTickPayload, SinkPublisher, StreamState, TopicPolicy,
};
use sentinel_desktop_lib::datahub::ring_buffer::ring_budget_bytes;
use sentinel_desktop_lib::datahub::{
    DataHubBroker, FrameKindDto, FrameSink, FreshnessCodeDto, LoopbackProducer, ManualClock,
    WallClock, BASE_REQUEST_MIN_INTERVAL,
};
use sentinel_desktop_lib::IpcError;

fn rig() -> (Arc<ManualClock>, DataHubBroker) {
    let clock = Arc::new(ManualClock::from_unix_ns(T0));
    let broker = DataHubBroker::new(clock.clone());
    (clock, broker)
}

fn eleven_topics() -> Vec<String> {
    let f = figi(1);
    vec![
        format!("market:quote:{}", f.as_str()),
        format!("market:book:{}", f.as_str()),
        format!("market:trade:{}", f.as_str()),
        "macro:pit:SYN.CPI.M".into(),
        "news:stream:markets".into(),
        "provider:health:loopback".into(),
        "prediction:book:venue-a:MKT-1".into(),
        "prediction:trade:venue-a:MKT-1".into(),
        "perp:book:hyperliquid:xyz:TSLA".into(),
        "perp:trade:venue-a:BTC-PERP".into(),
        "perp:stats:venue-a:BTC-PERP".into(),
    ]
}

#[test]
fn accepts_the_eleven_canonical_topic_forms() {
    let (_, broker) = rig();
    for topic in eleven_topics() {
        let sink = Collect::new();
        let id = broker.subscribe_topic(&topic, sink.clone()).unwrap();
        let frames = sink.take();
        assert_eq!(frames.len(), 1, "{topic}: one immediate freshness frame");
        let (h, batches) = &frames[0];
        assert_eq!(h.topic, topic);
        assert_eq!(h.kind, FrameKindDto::Freshness);
        assert_eq!(h.rows, 0);
        assert_eq!(h.code, FreshnessCodeDto::S, "never published → S");
        assert_eq!(h.updated_at_utc, "1970-01-01T00:00:00Z");
        assert_eq!(batches[0].schema().as_ref(), &stream_status_arrow_schema());
        assert_eq!(batches[0].num_rows(), 0);
        broker.unsubscribe_topic(id).unwrap();
    }
}

#[test]
fn rejects_raw_symbols_missing_venue_keys_and_long_topics() {
    let (_, broker) = rig();
    let long = format!("market:quote:{}", "A".repeat(257 - "market:quote:".len()));
    assert_eq!(long.len(), 257);
    for bad in [
        "market:quote:AAPL",
        "perp:book:BTCUSDT",
        long.as_str(),
        "",
        "market:quote",
    ] {
        assert!(
            matches!(
                broker.subscribe_topic(bad, Collect::new()),
                Err(IpcError::InvalidTopic { .. })
            ),
            "{bad}"
        );
    }
    assert_eq!(
        broker.unsubscribe_topic(999),
        Err(IpcError::UnknownSubscription { handle_id: 999 })
    );
}

#[tokio::test]
async fn rejects_envelopes_that_fail_validate() {
    let (_, broker) = rig();
    let (a, b) = (figi(1), figi(2));
    let family = env(
        DataHubTopic::MarketQuote(a.clone()),
        1,
        T0,
        trade(InstrumentKey::Figi(a.clone()), T0, 1.0),
    );
    assert!(matches!(
        broker.publish(family).await,
        Err(CoreError::InvalidTopic(_))
    ));
    let key = env(
        DataHubTopic::MarketQuote(a.clone()),
        2,
        T0,
        quote(&b, T0, 1.0),
    );
    assert!(matches!(
        broker.publish(key).await,
        Err(CoreError::InvalidTopic(_))
    ));
    let nan = env(
        DataHubTopic::MarketTrade(a.clone()),
        3,
        T0,
        trade(InstrumentKey::Figi(a), T0, f64::NAN),
    );
    assert!(matches!(
        broker.publish(nan).await,
        Err(CoreError::InvalidPayload(_))
    ));
    assert_eq!(broker.stats().rejected_invalid, 3);
    assert_eq!(broker.stats().published, 0);
}

#[tokio::test]
async fn sequence_is_checked_per_topic_and_provider() {
    let (_, broker) = rig();
    let f = figi(1);
    let topic = DataHubTopic::MarketQuote(f.clone());
    let from = |p: &str, seq: u64| {
        let mut e = env(topic.clone(), seq, T0, quote(&f, T0, 1.0));
        e.source_provider = provider(p);
        e
    };
    broker.publish(from("venue-a", 1)).await.unwrap();
    broker.publish(from("venue-b", 1)).await.unwrap();
    broker.publish(from("venue-a", 2)).await.unwrap();
    broker.publish(from("venue-b", 5)).await.unwrap();
    assert!(matches!(
        broker.publish(from("venue-a", 2)).await,
        Err(CoreError::InvalidTopic(_))
    ));
    assert!(matches!(
        broker.publish(from("venue-b", 4)).await,
        Err(CoreError::InvalidTopic(_))
    ));
    broker.publish(from("venue-a", 3)).await.unwrap();
    assert_eq!(broker.stats().dropped_out_of_order, 2);
    assert_eq!(broker.stats().published, 5);
}

async fn drive<P: DataHubPublisher>(publisher: &P) {
    let mut producer = LoopbackProducer::standard().unwrap();
    for envelope in producer.initial_snapshots(T0) {
        publisher.publish(envelope).await.unwrap();
    }
    producer.publish_n(publisher, 200, T0).await.unwrap();
}

#[tokio::test]
async fn broker_publisher_and_sink_publisher_yield_identical_frames() {
    let topics = LoopbackProducer::standard().unwrap().topics();
    let mut outputs = Vec::new();
    for via_sink in [false, true] {
        let (_, broker) = rig();
        let sinks: Vec<_> = topics
            .iter()
            .map(|t| {
                let s = Collect::new();
                broker.subscribe_topic(&t.to_string(), s.clone()).unwrap();
                s
            })
            .collect();
        if via_sink {
            drive(&SinkPublisher(Arc::new(broker.publisher()))).await;
        } else {
            drive(&broker.publisher()).await;
        }
        broker.flush_tick();
        outputs.push(sinks.iter().map(|s| s.raw()).collect::<Vec<_>>());
    }
    assert_eq!(outputs[0], outputs[1]);
    assert!(outputs[0].iter().all(|frames| frames.len() >= 2));
}

#[tokio::test]
async fn in_process_subscribers_receive_envelopes_until_unsubscribed() {
    let (_, broker) = rig();
    let f = figi(3);
    let topic = DataHubTopic::MarketQuote(f.clone());
    let id = broker
        .subscribe(&topic, TopicPolicy::for_topic(&topic))
        .await
        .unwrap();
    for seq in 1..=3 {
        broker
            .publish(env(
                topic.clone(),
                seq,
                T0,
                quote(&f, T0, f64::from(u32::try_from(seq).unwrap())),
            ))
            .await
            .unwrap();
    }
    for seq in 1..=3 {
        assert_eq!(broker.recv(id).await.unwrap().unwrap().sequence, seq);
    }
    broker.unsubscribe(id).await.unwrap();
    assert_eq!(broker.recv(id).await.unwrap(), None);
    let zero = TopicPolicy {
        ring_capacity: 0,
        ..TopicPolicy::default()
    };
    assert!(broker.subscribe(&topic, zero).await.is_err());
}

fn kinds(
    frames: &[(
        sentinel_desktop_lib::datahub::FrameHeaderDto,
        Vec<arrow_array::RecordBatch>,
    )],
) -> Vec<FrameKindDto> {
    frames.iter().map(|(h, _)| h.kind).collect()
}

#[tokio::test]
async fn last_value_wins_for_quote_stats_and_status() {
    let (_, broker) = rig();
    let f = figi(1);
    let perp = venue("venue-a:BTC-PERP");
    let q_topic = DataHubTopic::MarketQuote(f.clone());
    let s_topic = DataHubTopic::PerpStats(perp.clone());
    let (qs, ss) = (Collect::new(), Collect::new());
    broker
        .subscribe_topic(&q_topic.to_string(), qs.clone())
        .unwrap();
    broker
        .subscribe_topic(&s_topic.to_string(), ss.clone())
        .unwrap();
    qs.take();
    ss.take();
    for i in 1..=5_u32 {
        let seq = u64::from(i);
        broker
            .publish(env(q_topic.clone(), seq, T0, quote(&f, T0, f64::from(i))))
            .await
            .unwrap();
        broker
            .publish(env(
                s_topic.clone(),
                seq * 2,
                T0,
                stats(&perp, T0, f64::from(i) * 10.0),
            ))
            .await
            .unwrap();
        broker
            .publish(env(
                s_topic.clone(),
                seq * 2 + 1,
                T0,
                status(
                    InstrumentKey::Venue(perp.clone()),
                    if i == 5 {
                        StreamState::Live
                    } else {
                        StreamState::Stale
                    },
                ),
            ))
            .await
            .unwrap();
    }
    broker.flush_tick();
    let q = qs.take();
    assert_eq!(kinds(&q), vec![FrameKindDto::Quote]);
    assert_eq!(q[0].0.rows, 1);
    let last = q[0].1[0]
        .column(4)
        .as_any()
        .downcast_ref::<arrow_array::Float64Array>()
        .unwrap()
        .value(0);
    assert_eq!(last, 5.0);
    let s = ss.take();
    assert_eq!(
        kinds(&s),
        vec![FrameKindDto::PerpStats, FrameKindDto::Status]
    );
    assert_eq!((s[0].0.rows, s[1].0.rows), (1, 1));
    let mark = s[0].1[0]
        .column(2)
        .as_any()
        .downcast_ref::<arrow_array::Float64Array>()
        .unwrap()
        .value(0);
    assert_eq!(mark, 50.0);
    let state = s[1].1[0]
        .column(1)
        .as_any()
        .downcast_ref::<arrow_array::UInt8Array>()
        .unwrap()
        .value(0);
    assert_eq!(state, StreamState::Live.code());
}

#[tokio::test]
async fn frames_follow_the_kind_order_with_canonical_schemas() {
    let (_, broker) = rig();
    let f = figi(1);
    let book = DataHubTopic::MarketBook(f.clone());
    let trades = DataHubTopic::PerpTrade(venue("venue-a:BTC-PERP"));
    let quotes = DataHubTopic::MarketQuote(f.clone());
    let stats_t = DataHubTopic::PerpStats(venue("venue-a:BTC-PERP"));
    let sinks: Vec<_> = [&book, &trades, &quotes, &stats_t]
        .iter()
        .map(|t| {
            let s = Collect::new();
            broker.subscribe_topic(&t.to_string(), s.clone()).unwrap();
            s.take();
            s
        })
        .collect();
    let key = InstrumentKey::Figi(f.clone());
    let pkey = InstrumentKey::Venue(venue("venue-a:BTC-PERP"));
    let p = |t: &DataHubTopic, seq, payload| broker.accept(env(t.clone(), seq, T0, payload));
    // Arrival order deliberately differs from the frame order.
    p(&book, 1, status(key.clone(), StreamState::Live)).unwrap();
    p(&book, 3, snapshot(key.clone(), T0, 2)).unwrap();
    p(&book, 4, delta(key.clone(), T0, 3, 0.46)).unwrap();
    p(&book, 5, delta(key.clone(), T0, 4, 0.47)).unwrap();
    p(&trades, 1, status(pkey.clone(), StreamState::Live)).unwrap();
    p(&trades, 2, trade(pkey.clone(), T0, 100.0)).unwrap();
    p(&trades, 3, trade(pkey.clone(), T0, 101.0)).unwrap();
    p(&quotes, 1, status(key.clone(), StreamState::Live)).unwrap();
    p(&quotes, 2, quote(&f, T0, 1.0)).unwrap();
    p(&stats_t, 1, status(pkey.clone(), StreamState::Live)).unwrap();
    p(&stats_t, 2, stats(&venue("venue-a:BTC-PERP"), T0, 1.0)).unwrap();
    broker.flush_tick();
    let expected: [(&[FrameKindDto], &[Schema]); 4] = [
        (
            &[
                FrameKindDto::BookSnapshot,
                FrameKindDto::BookDelta,
                FrameKindDto::Status,
            ],
            &[
                orderbook_snapshot_arrow_schema(),
                orderbook_delta_arrow_schema(),
                stream_status_arrow_schema(),
            ],
        ),
        (
            &[FrameKindDto::Trade, FrameKindDto::Status],
            &[trade_tick_arrow_schema(), stream_status_arrow_schema()],
        ),
        (
            &[FrameKindDto::Quote, FrameKindDto::Status],
            &[quote_snapshot_arrow_schema(), stream_status_arrow_schema()],
        ),
        (
            &[FrameKindDto::PerpStats, FrameKindDto::Status],
            &[perp_stats_arrow_schema(), stream_status_arrow_schema()],
        ),
    ];
    for (sink, (want_kinds, want_schemas)) in sinks.iter().zip(expected) {
        let frames = sink.take();
        assert_eq!(kinds(&frames), want_kinds);
        for ((h, batches), schema) in frames.iter().zip(want_schemas) {
            assert_eq!(batches.len(), 1);
            assert_eq!(batches[0].schema().as_ref(), schema, "{:?}", h.kind);
            assert_eq!(usize::try_from(h.rows).unwrap(), batches[0].num_rows());
            assert_eq!(h.code, FreshnessCodeDto::A);
            assert_eq!(h.source_provider, "synthetic");
        }
    }
}

#[tokio::test]
async fn deltas_are_never_coalesced_and_snapshots_supersede() {
    let (_, broker) = rig();
    let f = figi(4);
    let topic = DataHubTopic::MarketBook(f.clone());
    let sink = Collect::new();
    broker
        .subscribe_topic(&topic.to_string(), sink.clone())
        .unwrap();
    sink.take();
    let key = InstrumentKey::Figi(f);
    let mut seq = live_book(&broker, &topic, &key, &sink).await;
    let mut next = || {
        seq += 1;
        seq
    };
    for i in 0..10 {
        broker
            .accept(env(
                topic.clone(),
                next(),
                T0,
                delta(key.clone(), T0, i, 0.5),
            ))
            .unwrap();
    }
    broker.flush_tick();
    let frames = sink.take();
    assert_eq!(kinds(&frames), vec![FrameKindDto::BookDelta]);
    assert_eq!(frames[0].0.rows, 10, "ten deltas, ten rows");
    broker
        .accept(env(
            topic.clone(),
            next(),
            T0,
            delta(key.clone(), T0, 10, 0.5),
        ))
        .unwrap();
    broker
        .accept(env(
            topic.clone(),
            next(),
            T0,
            snapshot(key.clone(), T0, 11),
        ))
        .unwrap();
    broker
        .accept(env(
            topic.clone(),
            next(),
            T0,
            delta(key.clone(), T0, 12, 0.5),
        ))
        .unwrap();
    broker.flush_tick();
    let frames = sink.take();
    assert_eq!(
        kinds(&frames),
        vec![FrameKindDto::BookSnapshot, FrameKindDto::BookDelta]
    );
    assert_eq!(frames[0].0.rows, 3, "2 bids + 1 ask");
    assert_eq!(frames[1].0.rows, 1, "only the delta after the snapshot");
}

async fn live_book(
    broker: &DataHubBroker,
    topic: &DataHubTopic,
    key: &InstrumentKey,
    sink: &Collect,
) -> u64 {
    broker
        .accept(env(topic.clone(), 1, T0, snapshot(key.clone(), T0, 1)))
        .unwrap();
    broker.flush_tick();
    let frames = sink.take();
    assert_eq!(frames.last().unwrap().0.code, FreshnessCodeDto::A);
    1
}

#[test]
fn a_quiet_book_stays_live_during_panel_opens_and_keepalives() {
    let (clock, broker) = rig();
    let f = figi(4);
    let topic = DataHubTopic::MarketBook(f.clone());
    let key = InstrumentKey::Figi(f);
    let existing = Collect::new();
    broker
        .subscribe_topic(&topic.to_string(), existing.clone())
        .unwrap();
    existing.take();
    broker
        .accept(env(topic.clone(), 1, T0, snapshot(key.clone(), T0, 1)))
        .unwrap();
    broker.flush_tick();
    let mut history = existing.take();
    for seq in 2..=3 {
        broker
            .accept(env(
                topic.clone(),
                seq,
                T0,
                delta(key.clone(), T0, seq, 0.5),
            ))
            .unwrap();
        broker.flush_tick();
        history.extend(existing.take());
    }
    assert_eq!(
        kinds(&history),
        vec![
            FrameKindDto::BookSnapshot,
            FrameKindDto::BookDelta,
            FrameKindDto::BookDelta
        ]
    );

    let late = Collect::new();
    broker
        .subscribe_topic(&topic.to_string(), late.clone())
        .unwrap();
    let mut initial = late.take();
    let (freshness, _) = initial.pop().unwrap();
    assert_eq!(freshness.kind, FrameKindDto::Freshness);
    assert_eq!(freshness.code, FreshnessCodeDto::A);
    assert!(!freshness.resync_required);
    assert_eq!(freshness.dropped, 0);
    assert_eq!(kinds(&initial), kinds(&history));
    for ((header, replayed), (_, original)) in initial.iter().zip(&history) {
        assert_eq!(
            replayed, original,
            "identical ordered changes reconstruct the same book"
        );
        assert_eq!(header.dropped, 0);
        assert_eq!(header.code, FreshnessCodeDto::A);
        assert!(!header.resync_required);
    }
    broker.flush_tick();
    assert!(existing.take().is_empty());

    for seq in 4..=53 {
        let transient = broker
            .subscribe_topic(&topic.to_string(), Collect::new())
            .unwrap();
        broker.unsubscribe_topic(transient).unwrap();
        clock.advance(std::time::Duration::from_secs(10));
        broker
            .accept(env(
                topic.clone(),
                seq,
                T0 + i64::try_from(seq - 3).unwrap() * 10 * SEC,
                status(key.clone(), StreamState::Live),
            ))
            .unwrap();
        broker.flush_tick();
        for sink in [&existing, &late] {
            let frames = sink.take();
            assert_eq!(kinds(&frames), vec![FrameKindDto::Status]);
            assert!(!frames[0].0.resync_required);
            assert_eq!(frames[0].0.code, FreshnessCodeDto::A);
        }
    }
    // Rejection of the next delta would request a producer snapshot.
    broker
        .accept(env(
            topic.clone(),
            54,
            T0 + 500 * SEC,
            delta(key, T0 + 500 * SEC, 54, 0.45),
        ))
        .unwrap();
    broker.flush_tick();
    assert_eq!(kinds(&existing.take()), vec![FrameKindDto::BookDelta]);
    assert_eq!(kinds(&late.take()), vec![FrameKindDto::BookDelta]);
    assert_eq!(broker.topic_badge(&topic), Some(FreshnessBadge::Live));
    assert_eq!(broker.stats().dropped_overflow, 0);
}

#[test]
fn replay_overflow_only_resyncs_the_new_sink() {
    let broker = DataHubBroker::with_policy_fn(Arc::new(ManualClock::from_unix_ns(T0)), |topic| {
        TopicPolicy {
            ring_capacity: 32,
            ..TopicPolicy::for_topic(topic)
        }
    });
    let f = figi(4);
    let topic = DataHubTopic::MarketBook(f.clone());
    let key = InstrumentKey::Figi(f);
    let existing = Collect::new();
    broker
        .subscribe_topic(&topic.to_string(), existing.clone())
        .unwrap();
    broker
        .accept(env(topic.clone(), 1, T0, snapshot(key.clone(), T0, 1)))
        .unwrap();
    broker.flush_tick();
    let first_late = Collect::new();
    let handle = broker
        .subscribe_topic(&topic.to_string(), first_late.clone())
        .unwrap();
    assert_eq!(
        kinds(&first_late.take()),
        vec![FrameKindDto::BookSnapshot, FrameKindDto::Freshness]
    );
    broker.unsubscribe_topic(handle).unwrap();
    existing.take();
    for seq in 2..=10 {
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
    assert_eq!(kinds(&existing.take()), vec![FrameKindDto::BookDelta; 9]);

    let late = Collect::new();
    broker
        .subscribe_topic(&topic.to_string(), late.clone())
        .unwrap();
    let initial = late.take();
    assert_eq!(kinds(&initial), vec![FrameKindDto::Freshness]);
    assert!(initial[0].0.resync_required);
    assert_eq!(initial[0].0.code, FreshnessCodeDto::S);
    assert_eq!(broker.topic_badge(&topic), Some(FreshnessBadge::Live));
    broker
        .accept(env(topic.clone(), 11, T0, delta(key.clone(), T0, 11, 0.5)))
        .unwrap();
    broker
        .accept(env(
            topic.clone(),
            12,
            T0,
            status(key.clone(), StreamState::Live),
        ))
        .unwrap();
    broker.flush_tick();
    let current = existing.take();
    assert_eq!(
        kinds(&current),
        vec![FrameKindDto::BookDelta, FrameKindDto::Status]
    );
    assert!(current
        .iter()
        .all(|(h, _)| !h.resync_required && h.code == FreshnessCodeDto::A));
    let waiting = late.take();
    assert_eq!(kinds(&waiting), vec![FrameKindDto::Status]);
    assert!(waiting[0].0.resync_required);
    assert_eq!(waiting[0].0.code, FreshnessCodeDto::S);

    broker
        .accept(env(topic.clone(), 13, T0, snapshot(key.clone(), T0, 13)))
        .unwrap();
    broker
        .accept(env(topic.clone(), 14, T0, delta(key, T0, 14, 0.5)))
        .unwrap();
    broker.flush_tick();
    for sink in [&existing, &late] {
        let frames = sink.take();
        assert_eq!(
            kinds(&frames),
            vec![FrameKindDto::BookSnapshot, FrameKindDto::BookDelta]
        );
        assert!(frames
            .iter()
            .all(|(h, _)| !h.resync_required && h.code == FreshnessCodeDto::A));
    }
    let latest = Collect::new();
    broker
        .subscribe_topic(&topic.to_string(), latest.clone())
        .unwrap();
    assert_eq!(
        kinds(&latest.take()),
        vec![
            FrameKindDto::BookSnapshot,
            FrameKindDto::BookDelta,
            FrameKindDto::Freshness
        ]
    );
    assert_eq!(broker.stats().dropped_overflow, 0);
}

#[test]
fn a_queued_snapshot_serves_a_new_book_subscriber() {
    let (_, broker) = rig();
    let f = figi(4);
    let topic = DataHubTopic::MarketBook(f.clone());
    let key = InstrumentKey::Figi(f);
    broker
        .subscribe_topic(&topic.to_string(), Collect::new())
        .unwrap();
    broker
        .accept(env(topic.clone(), 1, T0, snapshot(key.clone(), T0, 1)))
        .unwrap();

    let late = Collect::new();
    broker
        .subscribe_topic(&topic.to_string(), late.clone())
        .unwrap();
    broker
        .accept(env(topic, 2, T0, delta(key, T0, 2, 0.5)))
        .unwrap();
    broker.flush_tick();
    assert_eq!(
        kinds(&late.take()),
        vec![
            FrameKindDto::Freshness,
            FrameKindDto::BookSnapshot,
            FrameKindDto::BookDelta
        ]
    );
}

#[test]
fn a_delta_flushed_during_replay_reaches_the_new_sink_exactly_once() {
    struct FlushDuringReplay {
        broker: DataHubBroker,
        started: AtomicBool,
        frames: Arc<Collect>,
    }

    impl FrameSink for FlushDuringReplay {
        fn send_frame(&self, frame: Vec<u8>) -> bool {
            if !self.started.swap(true, Ordering::Relaxed) {
                self.broker.flush_tick();
            }
            self.frames.send_frame(frame)
        }
    }

    let (_, broker) = rig();
    let f = figi(4);
    let topic = DataHubTopic::MarketBook(f.clone());
    let key = InstrumentKey::Figi(f);
    let existing = Collect::new();
    broker
        .subscribe_topic(&topic.to_string(), existing.clone())
        .unwrap();
    existing.take();
    broker
        .accept(env(topic.clone(), 1, T0, snapshot(key.clone(), T0, 1)))
        .unwrap();
    broker.flush_tick();
    broker
        .accept(env(topic.clone(), 2, T0, delta(key.clone(), T0, 2, 0.5)))
        .unwrap();

    let late = Collect::new();
    broker
        .subscribe_topic(
            &topic.to_string(),
            Arc::new(FlushDuringReplay {
                broker: broker.clone(),
                started: AtomicBool::new(false),
                frames: late.clone(),
            }),
        )
        .unwrap();
    broker
        .accept(env(topic, 3, T0, delta(key, T0, 3, 0.45)))
        .unwrap();
    broker.flush_tick();
    let existing = existing.take();
    let late = late.take();
    assert_eq!(
        kinds(&late),
        vec![
            FrameKindDto::BookSnapshot,
            FrameKindDto::BookDelta,
            FrameKindDto::Freshness,
            FrameKindDto::BookDelta,
        ]
    );
    let replayed = late
        .iter()
        .filter(|(h, _)| h.kind != FrameKindDto::Freshness)
        .map(|(_, batch)| batch)
        .collect::<Vec<_>>();
    assert_eq!(
        replayed,
        existing.iter().map(|(_, batch)| batch).collect::<Vec<_>>()
    );
}

#[test]
fn a_book_resync_discarded_during_flush_is_announced_on_the_next_tick() {
    fn reject_snapshot(
        broker: &DataHubBroker,
        topic: &DataHubTopic,
        key: &InstrumentKey,
        seq: u64,
    ) {
        let MarketTickPayload::BookSnapshot(mut oversized) = snapshot(key.clone(), T0, seq) else {
            unreachable!();
        };
        oversized.bids = (1..=128)
            .rev()
            .map(|price| BookLevel {
                price: f64::from(price),
                size: 1.0,
            })
            .collect();
        oversized.asks.clear();
        assert!(matches!(
            broker.accept(env(
                topic.clone(),
                seq,
                T0,
                MarketTickPayload::BookSnapshot(oversized),
            )),
            Err(CoreError::Provider(_))
        ));
    }

    struct ResyncDuringSend {
        broker: DataHubBroker,
        armed: Arc<AtomicBool>,
        peer: DataHubTopic,
        peer_key: InstrumentKey,
        frames: Arc<Collect>,
    }

    impl FrameSink for ResyncDuringSend {
        fn send_frame(&self, frame: Vec<u8>) -> bool {
            if self.armed.swap(false, Ordering::Relaxed) {
                reject_snapshot(&self.broker, &self.peer, &self.peer_key, 3);
            }
            self.frames.send_frame(frame)
        }
    }

    let clock = Arc::new(ManualClock::from_unix_ns(T0));
    let broker = DataHubBroker::with_policy_fn(clock, |topic| TopicPolicy {
        ring_capacity: 8,
        ..TopicPolicy::for_topic(topic)
    });
    let armed = Arc::new(AtomicBool::new(false));
    let figis = [figi(4), figi(5)];
    let sinks = [Collect::new(), Collect::new()];
    let handles = std::array::from_fn::<_, 2, _>(|i| {
        broker
            .subscribe_topic(
                &DataHubTopic::MarketBook(figis[i].clone()).to_string(),
                Arc::new(ResyncDuringSend {
                    broker: broker.clone(),
                    armed: armed.clone(),
                    peer: DataHubTopic::MarketBook(figis[1 - i].clone()),
                    peer_key: InstrumentKey::Figi(figis[1 - i].clone()),
                    frames: sinks[i].clone(),
                }),
            )
            .unwrap()
    });
    for f in &figis {
        broker
            .accept(env(
                DataHubTopic::MarketBook(f.clone()),
                1,
                T0,
                snapshot(InstrumentKey::Figi(f.clone()), T0, 1),
            ))
            .unwrap();
    }
    broker.flush_tick();
    for sink in &sinks {
        let live = sink.take();
        assert_eq!(live.last().unwrap().0.code, FreshnessCodeDto::A);
        assert!(!live.last().unwrap().0.resync_required);
    }

    for f in figis {
        let topic = DataHubTopic::MarketBook(f.clone());
        reject_snapshot(&broker, &topic, &InstrumentKey::Figi(f), 2);
        assert_eq!(broker.topic_badge(&topic), Some(FreshnessBadge::Stale));
    }
    // Both topics have drained before either sink runs. The first sink invalidates
    // the other topic's in-flight notice regardless of HashMap iteration order.
    armed.store(true, Ordering::Relaxed);
    broker.flush_tick();
    let first: Vec<_> = sinks.iter().flat_map(|sink| sink.take()).collect();
    broker.flush_tick();
    let next: Vec<_> = sinks.iter().flat_map(|sink| sink.take()).collect();
    for handle in handles {
        broker.unsubscribe_topic(handle).unwrap();
    }
    assert_eq!(kinds(&first), vec![FrameKindDto::Freshness]);
    assert_eq!(kinds(&next), vec![FrameKindDto::Freshness]);
    assert_ne!(first[0].0.topic, next[0].0.topic);
    assert_eq!(next[0].0.code, FreshnessCodeDto::S);
    assert!(next[0].0.resync_required);
    assert_eq!(next[0].0.dropped, 2);
}

#[test]
fn a_new_book_sink_waits_for_a_snapshot_when_replay_keeps_changing() {
    struct AdvanceReplay {
        broker: DataHubBroker,
        topic: DataHubTopic,
        key: InstrumentKey,
        seq: Arc<AtomicU64>,
        frames: Arc<Collect>,
    }

    impl FrameSink for AdvanceReplay {
        fn send_frame(&self, frame: Vec<u8>) -> bool {
            let seq = self.seq.fetch_add(1, Ordering::Relaxed);
            if seq < 16 {
                self.broker
                    .accept(env(
                        self.topic.clone(),
                        seq,
                        T0,
                        snapshot(self.key.clone(), T0, seq),
                    ))
                    .unwrap();
                self.broker.flush_tick();
            }
            self.frames.send_frame(frame)
        }
    }

    let (_, broker) = rig();
    let f = figi(4);
    let topic = DataHubTopic::MarketBook(f.clone());
    let key = InstrumentKey::Figi(f);
    let existing = Collect::new();
    broker
        .subscribe_topic(&topic.to_string(), existing.clone())
        .unwrap();
    broker
        .accept(env(topic.clone(), 1, T0, snapshot(key.clone(), T0, 1)))
        .unwrap();
    broker.flush_tick();

    let late = Collect::new();
    let seq = Arc::new(AtomicU64::new(2));
    let handle = broker
        .subscribe_topic(
            &topic.to_string(),
            Arc::new(AdvanceReplay {
                broker: broker.clone(),
                topic: topic.clone(),
                key: key.clone(),
                seq: seq.clone(),
                frames: late.clone(),
            }),
        )
        .unwrap();
    seq.store(16, Ordering::Relaxed);
    let initial = late.take();
    let notice = &initial.last().unwrap().0;
    assert_eq!(notice.kind, FrameKindDto::Freshness);
    assert_eq!(notice.code, FreshnessCodeDto::S);
    assert!(notice.resync_required);
    assert_eq!(broker.topic_badge(&topic), Some(FreshnessBadge::Live));

    existing.take();
    broker
        .accept(env(topic.clone(), 16, T0, delta(key.clone(), T0, 16, 0.5)))
        .unwrap();
    broker.flush_tick();
    assert_eq!(kinds(&existing.take()), vec![FrameKindDto::BookDelta]);
    assert!(late.take().is_empty());
    broker
        .accept(env(topic, 17, T0, snapshot(key, T0, 17)))
        .unwrap();
    broker.flush_tick();
    broker.unsubscribe_topic(handle).unwrap();
    let recovered = late.take();
    assert_eq!(kinds(&recovered), vec![FrameKindDto::BookSnapshot]);
    assert_eq!(recovered[0].0.code, FreshnessCodeDto::A);
    assert!(!recovered[0].0.resync_required);
}

#[tokio::test]
async fn resync_survives_the_last_book_subscriber_leaving() {
    let (_, broker) = rig();
    let f = figi(4);
    let topic = DataHubTopic::MarketBook(f.clone());
    let key = InstrumentKey::Figi(f);
    let original = Collect::new();
    let handle = broker
        .subscribe_topic(&topic.to_string(), original.clone())
        .unwrap();
    original.take();
    live_book(&broker, &topic, &key, &original).await;
    broker
        .accept(env(
            topic.clone(),
            2,
            T0,
            status(key.clone(), StreamState::Resyncing),
        ))
        .unwrap();
    broker.unsubscribe_topic(handle).unwrap();

    let replacement = Collect::new();
    broker
        .subscribe_topic(&topic.to_string(), replacement.clone())
        .unwrap();
    let initial = replacement.take();
    assert_eq!(kinds(&initial), vec![FrameKindDto::Freshness]);
    assert!(initial[0].0.resync_required);
    assert!(matches!(
        broker.accept(env(topic.clone(), 3, T0, delta(key.clone(), T0, 3, 0.5))),
        Err(CoreError::Provider(_))
    ));
    broker.flush_tick();
    assert!(replacement.take().is_empty());
    broker
        .accept(env(topic.clone(), 4, T0, snapshot(key, T0, 4)))
        .unwrap();
    assert_eq!(broker.topic_badge(&topic), Some(FreshnessBadge::Stale));
    broker.flush_tick();
    let frames = replacement.take();
    assert_eq!(kinds(&frames), vec![FrameKindDto::BookSnapshot]);
    assert!(!frames[0].0.resync_required);
    assert_eq!(frames[0].0.code, FreshnessCodeDto::A);
}

#[test]
fn a_failed_book_snapshot_encode_cannot_release_deltas() {
    let clock = Arc::new(ManualClock::from_unix_ns(T0));
    let broker = DataHubBroker::with_policy_fn(clock, |topic| TopicPolicy {
        ring_capacity: 8_192,
        ..TopicPolicy::for_topic(topic)
    });
    let f = figi(4);
    let topic = DataHubTopic::MarketBook(f.clone());
    let key = InstrumentKey::Figi(f);
    let sink = Collect::new();
    broker
        .subscribe_topic(&topic.to_string(), sink.clone())
        .unwrap();
    sink.take();

    let MarketTickPayload::BookSnapshot(mut oversized) = snapshot(key.clone(), T0, 1) else {
        unreachable!();
    };
    oversized.bids = (1..=65_536)
        .rev()
        .map(|price| BookLevel {
            price: f64::from(price),
            size: 1.0,
        })
        .collect();
    oversized.asks.clear();
    broker
        .accept(env(
            topic.clone(),
            1,
            T0,
            MarketTickPayload::BookSnapshot(oversized),
        ))
        .unwrap();
    broker
        .accept(env(topic.clone(), 2, T0, delta(key.clone(), T0, 2, 0.5)))
        .unwrap();
    broker.flush_tick();
    assert!(sink.take().is_empty());
    assert_eq!(broker.stats().encode_failures, 1);
    assert!(matches!(
        broker.accept(env(topic.clone(), 3, T0, delta(key.clone(), T0, 3, 0.5))),
        Err(CoreError::Provider(_))
    ));
    broker.flush_tick();
    let notice = sink.take();
    assert_eq!(kinds(&notice), vec![FrameKindDto::Freshness]);
    assert!(notice[0].0.resync_required);
    assert_eq!(notice[0].0.dropped, 3);

    broker
        .accept(env(topic, 4, T0, snapshot(key, T0, 4)))
        .unwrap();
    broker.flush_tick();
    let frames = sink.take();
    assert_eq!(kinds(&frames), vec![FrameKindDto::BookSnapshot]);
    assert!(!frames[0].0.resync_required);
}

#[tokio::test]
async fn book_overflow_forces_resync_and_stale_until_the_next_snapshot() {
    let (_, broker) = rig();
    let f = figi(5);
    let topic = DataHubTopic::MarketBook(f.clone());
    let key = InstrumentKey::Figi(f);
    let sink = Collect::new();
    broker
        .subscribe_topic(&topic.to_string(), sink.clone())
        .unwrap();
    sink.take();
    let mut seq = live_book(&broker, &topic, &key, &sink).await;
    let capacity = TopicPolicy::for_topic(&topic).ring_capacity;
    assert!(!TopicPolicy::for_topic(&topic).drop_oldest);
    for _ in 0..capacity {
        seq += 1;
        broker
            .accept(env(
                topic.clone(),
                seq,
                T0,
                delta(key.clone(), T0, seq, 0.5),
            ))
            .unwrap();
    }
    // The overflowing delta is refused: the producer learns it must send a snapshot.
    seq += 1;
    assert!(matches!(
        broker.accept(env(
            topic.clone(),
            seq,
            T0,
            delta(key.clone(), T0, seq, 0.5),
        )),
        Err(CoreError::Provider(_))
    ));
    assert!(broker.stats().dropped_overflow >= u64::try_from(capacity).unwrap());
    broker.flush_tick();
    let frames = sink.take();
    assert_eq!(kinds(&frames), vec![FrameKindDto::Freshness]);
    let h = &frames[0].0;
    assert!(h.resync_required);
    assert_eq!(h.code, FreshnessCodeDto::S);
    assert_eq!(usize::try_from(h.dropped).unwrap(), capacity + 1);
    // Deltas before the snapshot are dropped and refused; the badge stays S.
    seq += 1;
    assert!(matches!(
        broker.accept(env(
            topic.clone(),
            seq,
            T0,
            delta(key.clone(), T0, seq, 0.5),
        )),
        Err(CoreError::Provider(_))
    ));
    broker.flush_tick();
    assert!(sink.take().is_empty());
    assert_eq!(broker.topic_badge(&topic), Some(FreshnessBadge::Stale));
    seq += 1;
    broker
        .accept(env(topic.clone(), seq, T0, snapshot(key.clone(), T0, seq)))
        .unwrap();
    broker.flush_tick();
    let frames = sink.take();
    assert_eq!(kinds(&frames), vec![FrameKindDto::BookSnapshot]);
    assert!(!frames[0].0.resync_required);
    assert_eq!(frames[0].0.code, FreshnessCodeDto::A);
    assert_eq!(frames[0].0.dropped, 1);
}

fn keep_oldest_trades(topic: &DataHubTopic) -> TopicPolicy {
    let policy = TopicPolicy::for_topic(topic);
    if matches!(topic, DataHubTopic::MarketTrade(_)) {
        TopicPolicy {
            ring_capacity: 2,
            drop_oldest: false,
            ..policy
        }
    } else {
        policy
    }
}

/// Every ring rejection reaches the producer as `CoreError::Provider`, through the
/// generic `publish` and the object-safe `try_publish` (gap G1 seam) alike; evicting
/// the oldest trade under `drop_oldest` stays accepted.
#[tokio::test]
async fn ring_rejections_reach_the_producer_as_provider_errors() {
    let clock = Arc::new(ManualClock::from_unix_ns(T0));
    let broker = DataHubBroker::with_policy_fn(clock, keep_oldest_trades);
    let publisher = broker.publisher();
    let sink = SinkPublisher(Arc::new(broker.publisher()));
    let is_provider = |r: Result<(), CoreError>| matches!(r, Err(CoreError::Provider(_)));

    // Book overflow forcing a resync, then a delta while awaiting the snapshot.
    let f = figi(10);
    let book = DataHubTopic::MarketBook(f.clone());
    let key = InstrumentKey::Figi(f);
    broker
        .subscribe_topic(&book.to_string(), Collect::new())
        .unwrap();
    let capacity = TopicPolicy::for_topic(&book).ring_capacity;
    let mut seq = 1_u64;
    broker
        .accept(env(book.clone(), seq, T0, snapshot(key.clone(), T0, seq)))
        .unwrap();
    broker.flush_tick();
    for _ in 0..capacity {
        seq += 1;
        sentinel_core::DataHubSink::try_publish(
            &publisher,
            env(book.clone(), seq, T0, delta(key.clone(), T0, seq, 0.5)),
        )
        .unwrap();
    }
    seq += 1;
    let overflow = env(book.clone(), seq, T0, delta(key.clone(), T0, seq, 0.5));
    assert!(is_provider(sentinel_core::DataHubSink::try_publish(
        &publisher, overflow
    )));
    let dropped_after_overflow = broker.stats().dropped_overflow;
    assert_eq!(
        dropped_after_overflow,
        u64::try_from(capacity).unwrap() + 1,
        "the pending book and the refused delta are counted"
    );
    seq += 1;
    let waiting = env(book.clone(), seq, T0, delta(key.clone(), T0, seq, 0.5));
    assert!(is_provider(sink.publish(waiting).await));
    seq += 1;
    let waiting = env(book.clone(), seq, T0, delta(key.clone(), T0, seq, 0.5));
    assert!(is_provider(publisher.publish(waiting).await));
    assert_eq!(broker.stats().dropped_overflow, dropped_after_overflow + 2);
    // The snapshot the producer is asked for is accepted and ends the resync.
    seq += 1;
    sink.publish(env(book.clone(), seq, T0, snapshot(key.clone(), T0, seq)))
        .await
        .unwrap();
    seq += 1;
    publisher
        .publish(env(book.clone(), seq, T0, delta(key.clone(), T0, seq, 0.5)))
        .await
        .unwrap();

    // A trade dropped as newest under `drop_oldest = false`.
    let f = figi(11);
    let trades = DataHubTopic::MarketTrade(f.clone());
    let key = InstrumentKey::Figi(f);
    broker
        .subscribe_topic(&trades.to_string(), Collect::new())
        .unwrap();
    for seq in 1..=2 {
        publisher
            .publish(env(trades.clone(), seq, T0, trade(key.clone(), T0, 1.0)))
            .await
            .unwrap();
    }
    let newest = env(trades.clone(), 3, T0, trade(key.clone(), T0, 3.0));
    assert!(is_provider(sentinel_core::DataHubSink::try_publish(
        &publisher, newest
    )));
    let newest = env(trades.clone(), 4, T0, trade(key.clone(), T0, 4.0));
    assert!(is_provider(sink.publish(newest).await));
    broker.flush_tick();
    publisher
        .publish(env(trades.clone(), 5, T0, trade(key.clone(), T0, 5.0)))
        .await
        .unwrap();

    // Evicting the oldest trade under the default `drop_oldest = true` is accepted.
    let (_, default_broker) = rig();
    let f = figi(12);
    let trades = DataHubTopic::MarketTrade(f.clone());
    let key = InstrumentKey::Figi(f);
    default_broker
        .subscribe_topic(&trades.to_string(), Collect::new())
        .unwrap();
    let n = TopicPolicy::for_topic(&trades).ring_capacity + 1;
    for seq in 1..=u64::try_from(n).unwrap() {
        default_broker
            .publisher()
            .publish(env(trades.clone(), seq, T0, trade(key.clone(), T0, 1.0)))
            .await
            .unwrap();
    }
    assert_eq!(default_broker.stats().dropped_overflow, 1);
}

#[tokio::test]
async fn resyncing_status_forces_resync_until_the_next_snapshot() {
    let (_, broker) = rig();
    let key = InstrumentKey::Venue(venue("venue-a:MKT-1"));
    let topic = DataHubTopic::PredictionBook(venue("venue-a:MKT-1"));
    let sink = Collect::new();
    broker
        .subscribe_topic(&topic.to_string(), sink.clone())
        .unwrap();
    sink.take();
    live_book(&broker, &topic, &key, &sink).await;
    broker
        .accept(env(topic.clone(), 2, T0, delta(key.clone(), T0, 2, 0.5)))
        .unwrap();
    broker
        .accept(env(
            topic.clone(),
            3,
            T0,
            status(key.clone(), StreamState::Resyncing),
        ))
        .unwrap();
    broker.flush_tick();
    let frames = sink.take();
    assert_eq!(kinds(&frames), vec![FrameKindDto::Status]);
    assert!(frames[0].0.resync_required);
    assert_eq!(frames[0].0.code, FreshnessCodeDto::S);
    assert_eq!(frames[0].0.dropped, 1, "the pending delta was dropped");
    broker
        .accept(env(topic.clone(), 4, T0, snapshot(key.clone(), T0, 4)))
        .unwrap();
    broker.flush_tick();
    let frames = sink.take();
    assert_eq!(kinds(&frames), vec![FrameKindDto::BookSnapshot]);
    assert!(!frames[0].0.resync_required);
    assert_eq!(frames[0].0.code, FreshnessCodeDto::A);
}

#[tokio::test]
async fn trade_overflow_drops_oldest_per_policy() {
    let (_, broker) = rig();
    let f = figi(6);
    let topic = DataHubTopic::MarketTrade(f.clone());
    let policy = TopicPolicy::for_topic(&topic);
    assert!(policy.drop_oldest);
    let sink = Collect::new();
    broker
        .subscribe_topic(&topic.to_string(), sink.clone())
        .unwrap();
    sink.take();
    let key = InstrumentKey::Figi(f);
    let n = policy.ring_capacity + 3;
    for i in 0..n {
        let seq = u64::try_from(i).unwrap() + 1;
        broker
            .accept(env(
                topic.clone(),
                seq,
                T0,
                trade(key.clone(), T0, 1.0 + f64::from(u32::try_from(i).unwrap())),
            ))
            .unwrap();
    }
    broker.flush_tick();
    let frames = sink.take();
    assert_eq!(kinds(&frames), vec![FrameKindDto::Trade]);
    assert!(usize::try_from(frames[0].0.rows).unwrap() <= policy.ring_capacity);
    assert!(frames[0].0.dropped >= 3);
    assert!(!frames[0].0.resync_required);
    let prices = frames[0].1[0]
        .column(2)
        .as_any()
        .downcast_ref::<arrow_array::Float64Array>()
        .unwrap()
        .clone();
    assert_eq!(
        prices.value(prices.len() - 1),
        1.0 + f64::from(u32::try_from(n - 1).unwrap()),
        "newest kept"
    );
}

#[test]
fn coalesces_500_tps_over_12_topics_at_16_and_8_ms_with_bounded_ram() {
    for cadence in [16_u16, 8] {
        let (clock, broker) = rig();
        broker.set_cadence_ms(cadence).unwrap();
        let mut producer = LoopbackProducer::standard().unwrap();
        let topics = producer.topics();
        let sinks: Vec<_> = topics
            .iter()
            .map(|t| {
                let s = Collect::new();
                broker.subscribe_topic(&t.to_string(), s.clone()).unwrap();
                s
            })
            .collect();
        for e in producer.initial_snapshots(T0) {
            broker.accept(e).unwrap();
        }
        let budget: usize = topics
            .iter()
            .map(|t| ring_budget_bytes(&TopicPolicy::for_topic(t)))
            .sum();
        assert!(budget <= 8 * 1024 * 1024, "{budget}");
        // Worst case: any 12 topics are at most 12 book rings.
        let worst =
            12 * ring_budget_bytes(&TopicPolicy::for_topic(&DataHubTopic::MarketBook(figi(1))));
        assert!(worst <= 8 * 1024 * 1024, "{worst}");
        // 500 ticks/s → 4 envelopes per 8 ms tick (8 per 16 ms).
        let per_tick = usize::from(cadence) / 2;
        let ticks = 1_000 / usize::from(cadence);
        let mut tick_with_frames = Vec::new();
        for tick in 0..ticks {
            clock.advance(std::time::Duration::from_millis(u64::from(cadence)));
            for _ in 0..per_tick {
                broker
                    .accept(producer.next_envelope(clock.unix_ns()))
                    .unwrap();
            }
            assert!(broker.ring_bytes() <= budget);
            // Ring plus replay peaks here: full rings and the previous flush's replay.
            assert!(broker.ring_bytes() + broker.replay_bytes() <= 16 * 1024 * 1024);
            let report = broker.flush_tick();
            if report.topics_flushed > 0 {
                tick_with_frames.push(tick);
            }
            // SPEC-0006 A7: book replay has its own 8 MB ceiling; ring plus replay ≤ 16 MB.
            let replay = broker.replay_bytes();
            assert!(replay <= 8 * 1024 * 1024, "{replay}");
            assert!(broker.ring_bytes() + replay <= 16 * 1024 * 1024, "{replay}");
        }
        // Streaming topics coalesce over max(cadence, 16 ms): every tick at 16 ms, every
        // second tick at 8 ms; never one frame per tick of data.
        let window = usize::try_from(sentinel_desktop_lib::datahub::effective_window_ticks(
            cadence, 16,
        ))
        .unwrap();
        assert!(
            tick_with_frames.iter().all(|t| (t + 1) % window == 0),
            "{cadence}: {tick_with_frames:?}"
        );
        // Per topic and per flush: at most one frame per payload kind (never per tick of
        // data), and every row arrives exactly once.
        let flushes = tick_with_frames.len();
        let mut rows = 0_usize;
        for sink in &sinks {
            let data: Vec<_> = sink
                .take()
                .into_iter()
                .filter(|(h, _)| h.kind != FrameKindDto::Freshness)
                .collect();
            assert!(
                data.len() <= flushes + 1,
                "{} frames for {flushes} flushes",
                data.len()
            );
            for (h, batches) in &data {
                assert!(matches!(
                    h.kind,
                    FrameKindDto::Quote | FrameKindDto::BookDelta | FrameKindDto::BookSnapshot
                ));
                assert_eq!(usize::try_from(h.rows).unwrap(), batches[0].num_rows());
                rows += if h.kind == FrameKindDto::BookSnapshot {
                    1
                } else {
                    batches[0].num_rows()
                };
            }
        }
        let published = usize::try_from(broker.stats().published).unwrap();
        // Quotes are last-value-wins, so rows ≤ envelopes; deltas and snapshots are exact.
        assert!(
            rows <= published && rows > 0,
            "{rows} rows for {published} envelopes"
        );
        assert_eq!(broker.stats().dropped_overflow, 0);
    }
}

#[test]
fn replay_ram_is_bounded_per_book_topic_and_in_total() {
    /// Accepts every frame and keeps none, so only the broker holds frame bytes.
    struct Discard;
    impl FrameSink for Discard {
        fn send_frame(&self, _frame: Vec<u8>) -> bool {
            true
        }
    }
    const DELTAS_PER_FLUSH: u64 = 16;

    // No book sink → no replay cache.
    let (_, idle) = rig();
    let f = figi(1);
    let quote_topic = DataHubTopic::MarketQuote(f.clone());
    idle.subscribe_topic(&quote_topic.to_string(), Arc::new(Discard))
        .unwrap();
    idle.accept(env(quote_topic, 1, T0, quote(&f, T0, 1.0)))
        .unwrap();
    let book_topic = DataHubTopic::MarketBook(f.clone());
    idle.accept(env(
        book_topic,
        1,
        T0,
        snapshot(InstrumentKey::Figi(f), T0, 1),
    ))
    .unwrap();
    idle.flush_tick();
    assert_eq!(idle.replay_bytes(), 0);

    let (_, broker) = rig();
    assert_eq!(broker.replay_bytes(), 0);
    let books: Vec<(DataHubTopic, InstrumentKey)> = (1..=12)
        .map(|n| {
            (
                DataHubTopic::MarketBook(figi(n)),
                InstrumentKey::Figi(figi(n)),
            )
        })
        .collect();
    let bound = ring_budget_bytes(&TopicPolicy::for_topic(&books[0].0));
    assert_eq!(bound, 655_360);
    let handles: Vec<u32> = books
        .iter()
        .map(|(topic, _)| {
            broker
                .subscribe_topic(&topic.to_string(), Arc::new(Discard))
                .unwrap()
        })
        .collect();
    let mut seq = vec![0_u64; books.len()];
    let mut held = vec![0_usize; books.len()];
    let snapshot_all = |seq: &mut [u64], held: &mut [usize]| {
        for (i, (topic, key)) in books.iter().enumerate() {
            seq[i] += 1;
            broker
                .accept(env(
                    topic.clone(),
                    seq[i],
                    T0,
                    snapshot(key.clone(), T0, seq[i]),
                ))
                .unwrap();
        }
        broker.flush_tick();
        let total = broker.replay_bytes();
        assert!(total > 0 && total <= 12 * bound, "{total}");
        // Every book holds the same single snapshot frame.
        assert_eq!(total % books.len(), 0, "{total}");
        held.fill(total / books.len());
    };
    snapshot_all(&mut seq, &mut held);

    // Round robin: one topic gets deltas per flush, so the change in `replay_bytes()` is
    // exactly that topic's cache. A cache that would pass its bound is emptied (A6).
    let mut reached = vec![false; books.len()];
    let mut peak_total = 0;
    let mut flushes = 0;
    while reached.contains(&false) {
        for (i, (topic, key)) in books.iter().enumerate() {
            if reached[i] {
                continue;
            }
            let before = broker.replay_bytes();
            for _ in 0..DELTAS_PER_FLUSH {
                seq[i] += 1;
                broker
                    .accept(env(
                        topic.clone(),
                        seq[i],
                        T0,
                        delta(key.clone(), T0, seq[i], 0.5),
                    ))
                    .unwrap();
            }
            broker.flush_tick();
            flushes += 1;
            let total = broker.replay_bytes();
            assert!(total <= 12 * bound, "{total} > 12 × {bound}");
            let others = before - held[i];
            held[i] = total - others;
            assert!(held[i] <= bound, "topic {i}: {} > {bound}", held[i]);
            if held[i] == 0 {
                reached[i] = true;
            }
            peak_total = peak_total.max(total);
        }
        assert!(flushes < 100_000, "replay caches never reached their bound");
    }
    // All twelve caches were close to their bound at the same time.
    assert!(peak_total > 11 * bound, "{peak_total}");
    assert_eq!(broker.replay_bytes(), 0, "every overflowed cache is empty");
    assert_eq!(broker.stats().dropped_overflow, 0);

    // Teardown releases the caches (A5/A6).
    snapshot_all(&mut seq, &mut held);
    for handle in handles {
        broker.unsubscribe_topic(handle).unwrap();
    }
    assert_eq!(broker.replay_bytes(), 0);
}

#[test]
fn subscribe_sends_freshness_before_a_flush_can_reach_the_new_sink() {
    struct FlushDuringFirstSend {
        broker: DataHubBroker,
        started: AtomicBool,
        frames: Arc<Collect>,
    }

    impl FrameSink for FlushDuringFirstSend {
        fn send_frame(&self, frame: Vec<u8>) -> bool {
            if !self.started.swap(true, Ordering::Relaxed) {
                // Flush before this callback records the initial frame, exercising the
                // interleaving without a thread scheduling dependency.
                self.broker.flush_tick();
            }
            self.frames.send_frame(frame)
        }
    }

    let (_, broker) = rig();
    let f = figi(7);
    let topic = DataHubTopic::MarketQuote(f.clone());
    let existing = Collect::new();
    broker
        .subscribe_topic(&topic.to_string(), existing.clone())
        .unwrap();
    existing.take();
    broker
        .accept(env(topic.clone(), 1, T0, quote(&f, T0, 1.0)))
        .unwrap();
    let frames = Collect::new();
    let handle = broker
        .subscribe_topic(
            &topic.to_string(),
            Arc::new(FlushDuringFirstSend {
                broker: broker.clone(),
                started: AtomicBool::new(false),
                frames: frames.clone(),
            }),
        )
        .unwrap();
    assert_eq!(kinds(&existing.take()), vec![FrameKindDto::Quote]);
    broker
        .accept(env(topic, 2, T0, quote(&f, T0, 2.0)))
        .unwrap();
    broker.flush_tick();
    broker.unsubscribe_topic(handle).unwrap();
    assert_eq!(
        kinds(&frames.take()),
        vec![FrameKindDto::Freshness, FrameKindDto::Quote]
    );
}

#[test]
fn a_sink_panic_does_not_disable_later_flushes() {
    struct PanickingSink(AtomicBool);

    impl FrameSink for PanickingSink {
        fn send_frame(&self, _: Vec<u8>) -> bool {
            assert!(
                !self.0.swap(false, Ordering::Relaxed),
                "sink panicked during flush"
            );
            true
        }
    }

    let (_, broker) = rig();
    let f = figi(7);
    let book = DataHubTopic::MarketBook(f.clone());
    let key = InstrumentKey::Figi(f.clone());
    let panicking = Arc::new(PanickingSink(AtomicBool::new(false)));
    let bad = broker
        .subscribe_topic(&book.to_string(), panicking.clone())
        .unwrap();
    let book_sink = Collect::new();
    broker
        .subscribe_topic(&book.to_string(), book_sink.clone())
        .unwrap();
    book_sink.take();
    broker
        .accept(env(book.clone(), 1, T0, snapshot(key.clone(), T0, 1)))
        .unwrap();
    broker.flush_tick();
    assert_eq!(kinds(&book_sink.take()), vec![FrameKindDto::BookSnapshot]);
    broker
        .accept(env(book.clone(), 2, T0, delta(key.clone(), T0, 2, 0.5)))
        .unwrap();
    panicking.0.store(true, Ordering::Relaxed);
    let failures = broker.stats().channel_failures;
    // The panic is contained: the sink is dropped like a closed channel and the healthy
    // sink still gets the delta, so the book keeps its continuity.
    broker.flush_tick();
    assert_eq!(broker.frame_subscriber_count(&book), 1);
    assert_eq!(broker.stats().channel_failures, failures + 1);
    assert_eq!(
        broker.unsubscribe_topic(bad),
        Err(IpcError::UnknownSubscription { handle_id: bad })
    );
    let delivered = book_sink.take();
    assert_eq!(kinds(&delivered), vec![FrameKindDto::BookDelta]);
    assert_eq!(delivered[0].0.code, FreshnessCodeDto::A);
    assert!(!delivered[0].0.resync_required);
    broker
        .accept(env(book.clone(), 3, T0, delta(key.clone(), T0, 3, 0.5)))
        .unwrap();
    broker.flush_tick();
    assert_eq!(kinds(&book_sink.take()), vec![FrameKindDto::BookDelta]);
    assert_eq!(broker.topic_badge(&book), Some(FreshnessBadge::Live));

    let topic = DataHubTopic::MarketQuote(f.clone());
    let good = Collect::new();
    broker
        .subscribe_topic(&topic.to_string(), good.clone())
        .unwrap();
    good.take();
    for seq in 2..=3 {
        broker
            .accept(env(topic.clone(), seq, T0, quote(&f, T0, 2.0)))
            .unwrap();
        assert_eq!(broker.flush_tick().data_frames, 1);
        assert_eq!(kinds(&good.take()), vec![FrameKindDto::Quote]);
    }
}

#[tokio::test(start_paused = true)]
async fn run_loop_survives_a_panicking_flush() {
    struct ArmedClock {
        inner: ManualClock,
        armed: AtomicBool,
    }

    impl WallClock for ArmedClock {
        fn now(&self) -> jiff::Timestamp {
            assert!(
                !self.armed.swap(false, Ordering::Relaxed),
                "clock panicked during flush"
            );
            self.inner.now()
        }
    }

    let clock = Arc::new(ArmedClock {
        inner: ManualClock::from_unix_ns(T0),
        armed: AtomicBool::new(false),
    });
    let broker = DataHubBroker::new(clock.clone());
    let f = figi(9);
    let topic = DataHubTopic::MarketQuote(f.clone());
    let sink = Collect::new();
    broker
        .subscribe_topic(&topic.to_string(), sink.clone())
        .unwrap();
    sink.take();
    let task = tokio::spawn(broker.clone().run());
    broker
        .accept(env(topic.clone(), 1, T0, quote(&f, T0, 1.0)))
        .unwrap();
    // The next `now()` is the first tick's, taken while only the flush lock is held.
    clock.armed.store(true, Ordering::Relaxed);
    tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    assert!(
        !clock.armed.load(Ordering::Relaxed),
        "the first tick panicked"
    );
    assert!(sink.take().is_empty(), "the panicking tick sent nothing");
    tokio::time::sleep(std::time::Duration::from_millis(16)).await;
    assert_eq!(kinds(&sink.take()), vec![FrameKindDto::Quote]);
    broker.close();
    task.await.unwrap();
}

#[test]
fn resubscribe_after_teardown_starts_with_zero_dropped() {
    let clock = Arc::new(ManualClock::from_unix_ns(T0));
    let broker = DataHubBroker::with_policy_fn(clock, keep_oldest_trades);
    let f = figi(8);
    let topic = DataHubTopic::MarketTrade(f.clone());
    let key = InstrumentKey::Figi(f);
    let first = broker
        .subscribe_topic(&topic.to_string(), Collect::new())
        .unwrap();
    for seq in 1..=2 {
        broker
            .accept(env(topic.clone(), seq, T0, trade(key.clone(), T0, 1.0)))
            .unwrap();
    }
    assert!(matches!(
        broker.accept(env(topic.clone(), 3, T0, trade(key.clone(), T0, 1.0))),
        Err(CoreError::Provider(_))
    ));
    broker.unsubscribe_topic(first).unwrap();

    let sink = Collect::new();
    broker
        .subscribe_topic(&topic.to_string(), sink.clone())
        .unwrap();
    sink.take();
    broker
        .accept(env(topic.clone(), 4, T0, trade(key, T0, 1.0)))
        .unwrap();
    broker.flush_tick();
    let frames = sink.take();
    assert_eq!(kinds(&frames), vec![FrameKindDto::Trade]);
    assert_eq!(
        frames[0].0.dropped, 0,
        "drops of the torn-down ring are gone"
    );
}

#[test]
fn unsubscribe_owner_releases_every_sink_of_a_reloaded_webview() {
    let (_, broker) = rig();
    let f = figi(7);
    let quotes = DataHubTopic::MarketQuote(f.clone());
    let trades = DataHubTopic::MarketTrade(f.clone());
    let key = InstrumentKey::Figi(f.clone());
    let (main_q, main_t, other_q) = (Collect::new(), Collect::new(), Collect::new());
    let old = broker
        .subscribe_topic_for("main", &quotes.to_string(), main_q.clone())
        .unwrap();
    broker
        .subscribe_topic_for("main", &trades.to_string(), main_t.clone())
        .unwrap();
    broker
        .subscribe_topic_for("other", &quotes.to_string(), other_q.clone())
        .unwrap();
    for sink in [&main_q, &main_t, &other_q] {
        sink.take();
    }
    let failures = broker.stats().channel_failures;

    assert_eq!(broker.unsubscribe_owner("main"), 2);
    assert_eq!(broker.frame_subscriber_count(&quotes), 1);
    assert_eq!(broker.frame_subscriber_count(&trades), 0);
    assert_eq!(broker.stats().channel_failures, failures + 2);
    assert_eq!(broker.unsubscribe_owner("main"), 0);

    broker
        .accept(env(quotes.clone(), 1, T0, quote(&f, T0, 1.0)))
        .unwrap();
    broker
        .accept(env(trades.clone(), 1, T0, trade(key, T0, 1.0)))
        .unwrap();
    broker.flush_tick();
    assert!(main_q.take().is_empty());
    assert!(main_t.take().is_empty());
    assert_eq!(kinds(&other_q.take()), vec![FrameKindDto::Quote]);
    assert_eq!(
        broker.unsubscribe_topic(old),
        Err(IpcError::UnknownSubscription { handle_id: old })
    );
}

#[test]
fn initial_freshness_does_not_consume_drops_pending_for_existing_sinks() {
    let clock = Arc::new(ManualClock::from_unix_ns(T0));
    let broker = DataHubBroker::with_policy_fn(clock, keep_oldest_trades);
    let f = figi(8);
    let topic = DataHubTopic::MarketTrade(f.clone());
    let key = InstrumentKey::Figi(f);
    let existing = Collect::new();
    broker
        .subscribe_topic(&topic.to_string(), existing.clone())
        .unwrap();
    existing.take();
    for seq in 1..=2 {
        broker
            .accept(env(topic.clone(), seq, T0, trade(key.clone(), T0, 1.0)))
            .unwrap();
    }
    assert!(broker
        .accept(env(topic.clone(), 3, T0, trade(key, T0, 1.0)))
        .is_err());

    let late = Collect::new();
    broker
        .subscribe_topic(&topic.to_string(), late.clone())
        .unwrap();
    let initial = late.take();
    assert_eq!(kinds(&initial), vec![FrameKindDto::Freshness]);
    assert_eq!(initial[0].0.dropped, 0);
    broker.flush_tick();
    let frames = existing.take();
    assert_eq!(kinds(&frames), vec![FrameKindDto::Trade]);
    assert_eq!(frames[0].0.dropped, 1);
}

#[test]
fn a_sink_panicking_on_its_initial_frame_is_rejected_and_counted() {
    struct PanicOnSend;

    impl FrameSink for PanicOnSend {
        fn send_frame(&self, _: Vec<u8>) -> bool {
            panic!("sink panicked on the initial frame");
        }
    }

    let (_, broker) = rig();
    let f = figi(7);
    let topic = DataHubTopic::MarketQuote(f.clone());
    let failures = broker.stats().channel_failures;
    assert_eq!(
        broker.subscribe_topic(&topic.to_string(), Arc::new(PanicOnSend)),
        Err(IpcError::internal("channel_closed"))
    );
    assert_eq!(broker.frame_subscriber_count(&topic), 0);
    assert_eq!(broker.stats().channel_failures, failures + 1);
    // The broker stays usable: a healthy sink subscribes and receives the next quote.
    let healthy = Collect::new();
    broker
        .subscribe_topic(&topic.to_string(), healthy.clone())
        .unwrap();
    broker
        .accept(env(topic.clone(), 1, T0, quote(&f, T0, 1.0)))
        .unwrap();
    broker.flush_tick();
    assert_eq!(
        kinds(&healthy.take()),
        vec![FrameKindDto::Freshness, FrameKindDto::Quote]
    );
}

#[test]
fn failed_channel_send_auto_unsubscribes_and_counts() {
    let (_, broker) = rig();
    let f = figi(7);
    let topic = DataHubTopic::MarketQuote(f.clone());
    let (alive, dead) = (Collect::new(), Collect::new());
    broker
        .subscribe_topic(&topic.to_string(), alive.clone())
        .unwrap();
    broker
        .subscribe_topic(&topic.to_string(), dead.clone())
        .unwrap();
    assert_eq!(broker.frame_subscriber_count(&topic), 2);
    dead.kill();
    broker
        .accept(env(topic.clone(), 1, T0, quote(&f, T0, 1.0)))
        .unwrap();
    broker.flush_tick();
    assert_eq!(broker.frame_subscriber_count(&topic), 1);
    assert_eq!(broker.stats().channel_failures, 1);
    assert_eq!(alive.take().len(), 2, "freshness + quote");
    let gone = Collect::new();
    gone.kill();
    assert!(matches!(
        broker.subscribe_topic(&topic.to_string(), gone),
        Err(IpcError::Internal { .. })
    ));
    assert_eq!(broker.frame_subscriber_count(&topic), 1);
}

#[tokio::test]
async fn closed_broker_rejects_publishers_with_provider_error() {
    let (_, broker) = rig();
    let f = figi(8);
    let sink = broker.publisher();
    broker.close();
    let e = env(
        DataHubTopic::MarketQuote(f.clone()),
        1,
        T0,
        quote(&f, T0, 1.0),
    );
    assert!(matches!(
        sentinel_core::DataHubSink::try_publish(&sink, e),
        Err(CoreError::Provider(_))
    ));
    assert!(matches!(
        broker.subscribe_topic(&format!("market:quote:{}", f.as_str()), Collect::new()),
        Err(IpcError::NotReady { .. })
    ));
}

#[tokio::test(start_paused = true)]
async fn run_loop_flushes_on_the_cadence() {
    let (clock, broker) = rig();
    let f = figi(9);
    let topic = DataHubTopic::MarketQuote(f.clone());
    let sink = Collect::new();
    broker
        .subscribe_topic(&topic.to_string(), sink.clone())
        .unwrap();
    sink.take();
    let task = tokio::spawn(broker.clone().run());
    broker
        .accept(env(topic.clone(), 1, T0, quote(&f, T0, 1.0)))
        .unwrap();
    tokio::time::sleep(std::time::Duration::from_millis(5)).await;
    assert!(
        sink.take().is_empty(),
        "nothing before the first 16 ms tick"
    );
    clock.advance(std::time::Duration::from_millis(16));
    tokio::time::sleep(std::time::Duration::from_millis(12)).await;
    assert_eq!(kinds(&sink.take()), vec![FrameKindDto::Quote]);
    broker.set_cadence_ms(8).unwrap();
    broker.close();
    task.await.unwrap();
}

// SPEC-0006 A6: the "base wanted" signal.

const PAST_WINDOW: std::time::Duration = BASE_REQUEST_MIN_INTERVAL;

/// `true` when the base-request `Notify` holds a wake-up (which this consumes).
async fn base_woken(broker: &DataHubBroker) -> bool {
    tokio::time::timeout(
        std::time::Duration::from_millis(1),
        broker.base_requests_notified(),
    )
    .await
    .is_ok()
}

#[tokio::test(start_paused = true)]
async fn a_book_newcomer_without_replay_raises_a_base_request() {
    let (clock, broker) = small_book_rig();
    let f = figi(4);
    let topic = DataHubTopic::MarketBook(f.clone());
    let key = InstrumentKey::Figi(f);
    let existing = Collect::new();
    broker
        .subscribe_topic(&topic.to_string(), existing.clone())
        .unwrap();
    // The first sink of a fresh book topic has no base either.
    assert!(base_woken(&broker).await);
    assert_eq!(broker.take_base_requests(), vec![topic.clone()]);
    // Past the window first, so a flag raised by the overflow would be reported.
    clock.advance(PAST_WINDOW);
    let seq = overflow_replay(&broker, &topic, &key, 0);
    existing.take();
    assert!(
        broker.take_base_requests().is_empty(),
        "a replay overflow alone"
    );
    assert!(!base_woken(&broker).await);

    let late = Collect::new();
    broker
        .subscribe_topic(&topic.to_string(), late.clone())
        .unwrap();
    assert_eq!(kinds(&late.take()), vec![FrameKindDto::Freshness]);
    assert!(
        base_woken(&broker).await,
        "woken without waiting for a tick"
    );
    assert_eq!(broker.take_base_requests(), vec![topic.clone()]);
    assert!(broker.take_base_requests().is_empty(), "reported once");

    broker
        .accept(env(
            topic.clone(),
            seq + 1,
            T0,
            delta(key, T0, seq + 1, 0.5),
        ))
        .unwrap();
    broker.flush_tick();
    assert_eq!(kinds(&existing.take()), vec![FrameKindDto::BookDelta]);
    assert!(
        late.take().is_empty(),
        "the newcomer still waits for a base"
    );
}

#[test]
fn several_book_newcomers_yield_one_base_request_per_topic() {
    let (clock, broker) = small_book_rig();
    let topics: Vec<_> = [figi(4), figi(5)]
        .into_iter()
        .map(|f| {
            let topic = DataHubTopic::MarketBook(f.clone());
            broker
                .subscribe_topic(&topic.to_string(), Collect::new())
                .unwrap();
            overflow_replay(&broker, &topic, &InstrumentKey::Figi(f), 0);
            topic
        })
        .collect();
    assert!(
        broker.take_base_requests().is_empty(),
        "cleared by the snapshots"
    );
    clock.advance(PAST_WINDOW);
    for topic in &topics {
        for _ in 0..3 {
            broker
                .subscribe_topic(&topic.to_string(), Collect::new())
                .unwrap();
        }
    }
    let mut reported = broker.take_base_requests();
    reported.sort_by_key(ToString::to_string);
    let mut expected = topics;
    expected.sort_by_key(ToString::to_string);
    assert_eq!(reported, expected);
    assert!(broker.take_base_requests().is_empty());
}

#[tokio::test(start_paused = true)]
async fn a_base_request_inside_the_window_is_reported_when_it_ends() {
    let (clock, broker) = small_book_rig();
    let f = figi(4);
    let topic = DataHubTopic::MarketBook(f.clone());
    let key = InstrumentKey::Figi(f);
    broker
        .subscribe_topic(&topic.to_string(), Collect::new())
        .unwrap();
    overflow_replay(&broker, &topic, &key, 0);
    clock.advance(PAST_WINDOW);
    broker
        .subscribe_topic(&topic.to_string(), Collect::new())
        .unwrap();
    assert!(base_woken(&broker).await);
    assert_eq!(broker.take_base_requests(), vec![topic.clone()]);

    // The producer answers, then the replay cache overflows again.
    overflow_replay(&broker, &topic, &key, 10);
    clock.advance(std::time::Duration::from_millis(500));
    broker
        .subscribe_topic(&topic.to_string(), Collect::new())
        .unwrap();
    assert!(broker.take_base_requests().is_empty(), "inside the window");
    broker.flush_tick();
    assert!(!base_woken(&broker).await, "no wake-up inside the window");

    clock.advance(std::time::Duration::from_millis(499));
    broker.flush_tick();
    assert!(!base_woken(&broker).await);
    assert!(broker.take_base_requests().is_empty(), "still pending");

    clock.advance(std::time::Duration::from_millis(1));
    broker.flush_tick();
    assert!(
        base_woken(&broker).await,
        "the flush tick wakes at window end"
    );
    broker.flush_tick();
    assert!(!base_woken(&broker).await, "one wake-up per pending flag");
    assert_eq!(broker.take_base_requests(), vec![topic]);
    assert!(broker.take_base_requests().is_empty(), "exactly once");
}

#[tokio::test(start_paused = true)]
async fn a_flushed_snapshot_clears_a_pending_base_request() {
    let (clock, broker) = small_book_rig();
    let f = figi(4);
    let topic = DataHubTopic::MarketBook(f.clone());
    let key = InstrumentKey::Figi(f);
    broker
        .subscribe_topic(&topic.to_string(), Collect::new())
        .unwrap();
    assert!(base_woken(&broker).await);
    assert_eq!(broker.take_base_requests(), vec![topic.clone()]);
    let seq = overflow_replay(&broker, &topic, &key, 0);
    clock.advance(std::time::Duration::from_millis(500));
    let late = Collect::new();
    broker
        .subscribe_topic(&topic.to_string(), late.clone())
        .unwrap();
    late.take();
    broker
        .accept(env(topic.clone(), seq + 1, T0, snapshot(key, T0, seq + 1)))
        .unwrap();
    broker.flush_tick();
    assert_eq!(kinds(&late.take()), vec![FrameKindDto::BookSnapshot]);

    clock.advance(PAST_WINDOW);
    broker.flush_tick();
    assert!(!base_woken(&broker).await);
    assert!(
        broker.take_base_requests().is_empty(),
        "nothing is reported"
    );
}

#[test]
fn a_forced_resync_raises_a_base_request() {
    struct ArmedClock {
        inner: ManualClock,
        armed: AtomicBool,
    }

    impl WallClock for ArmedClock {
        fn now(&self) -> jiff::Timestamp {
            assert!(
                !self.armed.swap(false, Ordering::Relaxed),
                "clock panicked during flush"
            );
            self.inner.now()
        }
    }

    // Ring overflow.
    let (clock, broker) = rig();
    let f = figi(5);
    let topic = DataHubTopic::MarketBook(f.clone());
    let key = InstrumentKey::Figi(f);
    broker
        .subscribe_topic(&topic.to_string(), Collect::new())
        .unwrap();
    assert_eq!(broker.take_base_requests(), vec![topic.clone()]);
    broker
        .accept(env(topic.clone(), 1, T0, snapshot(key.clone(), T0, 1)))
        .unwrap();
    broker.flush_tick();
    clock.advance(PAST_WINDOW);
    let capacity = TopicPolicy::for_topic(&topic).ring_capacity;
    let mut seq = 1;
    for _ in 0..capacity {
        seq += 1;
        broker
            .accept(env(
                topic.clone(),
                seq,
                T0,
                delta(key.clone(), T0, seq, 0.5),
            ))
            .unwrap();
    }
    assert!(broker.take_base_requests().is_empty());
    seq += 1;
    assert!(broker
        .accept(env(topic.clone(), seq, T0, delta(key, T0, seq, 0.5)))
        .is_err());
    assert_eq!(broker.take_base_requests(), vec![topic]);

    // A book frame that cannot be encoded (`restore_book_resync`).
    let clock = Arc::new(ManualClock::from_unix_ns(T0));
    let broker = DataHubBroker::with_policy_fn(clock.clone(), |topic| TopicPolicy {
        ring_capacity: 8_192,
        ..TopicPolicy::for_topic(topic)
    });
    let f = figi(4);
    let topic = DataHubTopic::MarketBook(f.clone());
    let key = InstrumentKey::Figi(f);
    broker
        .subscribe_topic(&topic.to_string(), Collect::new())
        .unwrap();
    assert_eq!(broker.take_base_requests(), vec![topic.clone()]);
    clock.advance(PAST_WINDOW);
    let MarketTickPayload::BookSnapshot(mut oversized) = snapshot(key, T0, 1) else {
        unreachable!();
    };
    oversized.bids = (1..=65_536)
        .rev()
        .map(|price| BookLevel {
            price: f64::from(price),
            size: 1.0,
        })
        .collect();
    oversized.asks.clear();
    broker
        .accept(env(
            topic.clone(),
            1,
            T0,
            MarketTickPayload::BookSnapshot(oversized),
        ))
        .unwrap();
    assert!(broker.take_base_requests().is_empty());
    broker.flush_tick();
    assert_eq!(broker.stats().encode_failures, 1);
    assert_eq!(broker.take_base_requests(), vec![topic]);

    // Recovery from a flush interrupted by a panic.
    let clock = Arc::new(ArmedClock {
        inner: ManualClock::from_unix_ns(T0),
        armed: AtomicBool::new(false),
    });
    let broker = DataHubBroker::new(clock.clone());
    let f = figi(6);
    let topic = DataHubTopic::MarketBook(f.clone());
    let key = InstrumentKey::Figi(f);
    broker
        .subscribe_topic(&topic.to_string(), Collect::new())
        .unwrap();
    assert_eq!(broker.take_base_requests(), vec![topic.clone()]);
    broker
        .accept(env(topic.clone(), 1, T0, snapshot(key, T0, 1)))
        .unwrap();
    broker.flush_tick();
    clock.inner.advance(PAST_WINDOW);
    clock.armed.store(true, Ordering::Relaxed);
    let flush = std::panic::AssertUnwindSafe(|| broker.flush_tick());
    assert!(std::panic::catch_unwind(flush).is_err());
    assert!(broker.take_base_requests().is_empty());
    broker.flush_tick();
    assert_eq!(broker.take_base_requests(), vec![topic.clone()]);
    assert_eq!(broker.topic_badge(&topic), Some(FreshnessBadge::Stale));
}

#[test]
fn an_accepted_status_does_not_raise_a_base_request() {
    let (clock, broker) = rig();
    let key = InstrumentKey::Venue(venue("venue-a:MKT-1"));
    let topic = DataHubTopic::PredictionBook(venue("venue-a:MKT-1"));
    broker
        .subscribe_topic(&topic.to_string(), Collect::new())
        .unwrap();
    assert_eq!(broker.take_base_requests(), vec![topic.clone()]);
    clock.advance(PAST_WINDOW);
    let mut seq = 0;
    for state in [
        StreamState::Stale,
        StreamState::Resyncing,
        StreamState::Closed,
    ] {
        seq += 1;
        broker
            .accept(env(topic.clone(), seq, T0, snapshot(key.clone(), T0, seq)))
            .unwrap();
        broker.flush_tick();
        seq += 1;
        broker
            .accept(env(topic.clone(), seq, T0, status(key.clone(), state)))
            .unwrap();
        broker.flush_tick();
        assert_eq!(broker.topic_badge(&topic), Some(FreshnessBadge::Stale));
        assert!(broker.take_base_requests().is_empty(), "{state:?}");
    }
}

/// Observable contract only: non-book rings never force a resync, so this pins the
/// absence of requests end to end; the `is_book` guard itself is exercised by the unit
/// test `only_a_book_topic_with_a_frame_sink_raises_the_base_flag` in `datahub::broker`.
#[test]
fn a_non_book_topic_never_raises_a_base_request() {
    let clock = Arc::new(ManualClock::from_unix_ns(T0));
    let broker = DataHubBroker::with_policy_fn(clock, keep_oldest_trades);
    let f = figi(8);
    let quotes = DataHubTopic::MarketQuote(f.clone());
    let trades = DataHubTopic::MarketTrade(f.clone());
    let key = InstrumentKey::Figi(f.clone());
    for topic in [&quotes, &trades] {
        broker
            .subscribe_topic(&topic.to_string(), Collect::new())
            .unwrap();
    }
    for seq in 1..=3 {
        let _ = broker.accept(env(
            trades.clone(),
            seq * 2,
            T0,
            trade(key.clone(), T0, 1.0),
        ));
        broker
            .accept(env(
                trades.clone(),
                seq * 2 + 1,
                T0,
                status(key.clone(), StreamState::Resyncing),
            ))
            .unwrap();
        broker
            .accept(env(quotes.clone(), seq, T0, quote(&f, T0, 1.0)))
            .unwrap();
    }
    broker.flush_tick();
    assert!(broker.stats().dropped_overflow > 0);
    assert!(broker.take_base_requests().is_empty());
}

#[tokio::test(start_paused = true)]
async fn a_base_request_skipped_after_a_backward_clock_step_is_woken_again() {
    let (clock, broker) = small_book_rig();
    let f = figi(4);
    let topic = DataHubTopic::MarketBook(f.clone());
    let key = InstrumentKey::Figi(f);
    broker
        .subscribe_topic(&topic.to_string(), Collect::new())
        .unwrap();
    assert!(base_woken(&broker).await);
    assert_eq!(broker.take_base_requests(), vec![topic.clone()]);
    overflow_replay(&broker, &topic, &key, 0);

    // Raised outside the window: woken at once.
    clock.advance(PAST_WINDOW);
    broker
        .subscribe_topic(&topic.to_string(), Collect::new())
        .unwrap();
    assert!(base_woken(&broker).await);
    // The wall clock steps back into the window before the consumer drains.
    clock.set_unix_ns(T0 + 500_000_000);
    assert!(broker.take_base_requests().is_empty(), "inside the window");
    broker.flush_tick();
    assert!(!base_woken(&broker).await);

    clock.set_unix_ns(T0 + 1_000_000_000);
    broker.flush_tick();
    assert!(
        base_woken(&broker).await,
        "the skipped flag is woken again at window end"
    );
    assert_eq!(broker.take_base_requests(), vec![topic]);
}

#[tokio::test(start_paused = true)]
async fn close_wakes_a_base_request_consumer() {
    let (_clock, broker) = small_book_rig();
    let topic = DataHubTopic::MarketBook(figi(4));
    broker
        .subscribe_topic(&topic.to_string(), Collect::new())
        .unwrap();
    assert!(base_woken(&broker).await);
    assert_eq!(broker.take_base_requests(), vec![topic]);
    assert!(!base_woken(&broker).await, "no stored wake-up");

    let waiter = {
        let broker = broker.clone();
        tokio::spawn(async move {
            broker.base_requests_notified().await;
            broker.is_closed()
        })
    };
    tokio::task::yield_now().await;
    broker.close();
    let closed = tokio::time::timeout(std::time::Duration::from_millis(1), waiter)
        .await
        .expect("close wakes the consumer")
        .unwrap();
    assert!(closed);
    assert!(broker.take_base_requests().is_empty());
}

#[tokio::test(start_paused = true)]
async fn the_last_book_sink_leaving_drops_a_pending_base_request() {
    let (clock, broker) = small_book_rig();
    let f = figi(4);
    let topic = DataHubTopic::MarketBook(f.clone());
    let key = InstrumentKey::Figi(f);
    let first = broker
        .subscribe_topic(&topic.to_string(), Collect::new())
        .unwrap();
    assert!(base_woken(&broker).await);
    assert_eq!(broker.take_base_requests(), vec![topic.clone()]);
    overflow_replay(&broker, &topic, &key, 0);
    clock.advance(std::time::Duration::from_millis(500));
    broker
        .subscribe_topic_for("main", &topic.to_string(), Collect::new())
        .unwrap();
    assert!(broker.take_base_requests().is_empty(), "pending");
    broker.unsubscribe_topic(first).unwrap();
    assert_eq!(broker.unsubscribe_owner("main"), 1);
    assert_eq!(broker.frame_subscriber_count(&topic), 0);
    clock.advance(PAST_WINDOW);
    broker.flush_tick();
    assert!(!base_woken(&broker).await);
    assert!(
        broker.take_base_requests().is_empty(),
        "dropped at teardown"
    );
}
