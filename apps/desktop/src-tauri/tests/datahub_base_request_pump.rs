//! SPEC-0006 Amendment A6.1: the base-request pump drains the broker's "base wanted"
//! reports into a `BaseRequestSink` (ManualClock + paused `tokio` time, synthetic data only).
#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;

use std::sync::{Arc, Mutex};
use std::time::Duration;

use common::*;
use sentinel_core::{DataHubTopic, InstrumentKey, TopicPolicy};
use sentinel_desktop_lib::datahub::{
    run_base_request_pump, BaseRequestSink, DataHubBroker, ManualClock, NoopBaseRequestSink,
    BASE_REQUEST_MIN_INTERVAL,
};

/// Records every forwarded topic in order.
#[derive(Default)]
struct Recording(Mutex<Vec<DataHubTopic>>);

impl Recording {
    fn topics(&self) -> Vec<DataHubTopic> {
        self.0.lock().unwrap().clone()
    }
}

impl BaseRequestSink for Recording {
    fn forward(&self, topic: DataHubTopic) {
        self.0.lock().unwrap().push(topic);
    }
}

fn small_book_rig() -> (Arc<ManualClock>, DataHubBroker) {
    let clock = Arc::new(ManualClock::from_unix_ns(T0));
    let broker = DataHubBroker::with_policy_fn(clock.clone(), |topic| TopicPolicy {
        ring_capacity: 32,
        ..TopicPolicy::for_topic(topic)
    });
    (clock, broker)
}

/// Flushes a snapshot, then deltas until the replay cache of a 32-entry book ring has
/// overflowed; returns the last sequence used.
fn overflow_replay(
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

/// Lets the spawned pump run until it waits again (paused time advances only when idle).
async fn settle() {
    tokio::time::sleep(Duration::from_millis(1)).await;
}

fn spawn_pump(
    broker: &DataHubBroker,
    sink: Arc<dyn BaseRequestSink>,
) -> tokio::task::JoinHandle<()> {
    tokio::spawn(run_base_request_pump(broker.clone(), sink))
}

#[tokio::test(start_paused = true)]
async fn base_request_pump_forwards_each_drained_topic_once() {
    let (clock, broker) = small_book_rig();
    let f = figi(4);
    let topic = DataHubTopic::MarketBook(f.clone());
    let key = InstrumentKey::Figi(f);
    let sink = Arc::new(Recording::default());
    let pump = spawn_pump(&broker, sink.clone());

    // The first sink of a fresh book topic has no base.
    broker
        .subscribe_topic(&topic.to_string(), Collect::new())
        .unwrap();
    settle().await;
    assert_eq!(sink.topics(), vec![topic.clone()]);

    // A replay-cache overflow alone forwards nothing.
    clock.advance(BASE_REQUEST_MIN_INTERVAL);
    overflow_replay(&broker, &topic, &key, 0);
    settle().await;
    assert_eq!(sink.topics(), vec![topic.clone()]);

    // A late book sink without a usable replay reaches the sink exactly once.
    broker
        .subscribe_topic(&topic.to_string(), Collect::new())
        .unwrap();
    settle().await;
    assert_eq!(sink.topics(), vec![topic.clone(), topic.clone()]);
    for _ in 0..3 {
        broker.flush_tick();
        settle().await;
    }
    assert_eq!(sink.topics(), vec![topic.clone(), topic], "exactly once");
    assert!(!pump.is_finished());
    broker.close();
    pump.await.unwrap();
}

#[tokio::test(start_paused = true)]
async fn base_request_pump_forwards_a_windowed_request_when_it_ends() {
    let (clock, broker) = small_book_rig();
    let f = figi(4);
    let topic = DataHubTopic::MarketBook(f.clone());
    let key = InstrumentKey::Figi(f);
    broker
        .subscribe_topic(&topic.to_string(), Collect::new())
        .unwrap();
    overflow_replay(&broker, &topic, &key, 0);
    // The flushed snapshot cleared the fresh topic's request; its stored wake-up only
    // yields an empty drain once the pump starts.
    let sink = Arc::new(Recording::default());
    let pump = spawn_pump(&broker, sink.clone());
    settle().await;
    assert!(sink.topics().is_empty());

    clock.advance(BASE_REQUEST_MIN_INTERVAL);
    broker
        .subscribe_topic(&topic.to_string(), Collect::new())
        .unwrap();
    settle().await;
    assert_eq!(sink.topics(), vec![topic.clone()]);

    // The producer answers, then the replay cache overflows again; a second request
    // 500 ms later is inside the window.
    overflow_replay(&broker, &topic, &key, 10);
    clock.advance(Duration::from_millis(500));
    broker
        .subscribe_topic(&topic.to_string(), Collect::new())
        .unwrap();
    broker.flush_tick();
    settle().await;
    assert_eq!(sink.topics(), vec![topic.clone()], "inside the window");

    clock.advance(Duration::from_millis(499));
    broker.flush_tick();
    settle().await;
    assert_eq!(sink.topics(), vec![topic.clone()], "still pending");

    // The window ends: the next flush tick wakes the pump, with no further subscribe.
    clock.advance(Duration::from_millis(1));
    broker.flush_tick();
    settle().await;
    assert_eq!(sink.topics(), vec![topic.clone(), topic.clone()]);
    broker.flush_tick();
    settle().await;
    assert_eq!(sink.topics(), vec![topic.clone(), topic], "exactly once");
    broker.close();
    pump.await.unwrap();
}

#[tokio::test(start_paused = true)]
async fn base_request_pump_stops_when_the_broker_closes() {
    // Closed while the pump waits.
    let (_clock, broker) = small_book_rig();
    let sink = Arc::new(NoopBaseRequestSink::new());
    let pump = spawn_pump(&broker, sink.clone());
    settle().await;
    assert!(!pump.is_finished());
    broker.close();
    tokio::time::timeout(Duration::from_millis(10), pump)
        .await
        .expect("the pump returns after close")
        .unwrap();

    // Closed before the pump's first await, with a pending base request: the pump returns
    // at once and forwards nothing.
    let (_clock, broker) = small_book_rig();
    broker
        .subscribe_topic(
            &DataHubTopic::MarketBook(figi(4)).to_string(),
            Collect::new(),
        )
        .unwrap();
    broker.close();
    let sink = Arc::new(NoopBaseRequestSink::new());
    tokio::time::timeout(
        Duration::from_millis(10),
        run_base_request_pump(broker.clone(), sink.clone()),
    )
    .await
    .expect("the pump returns when closed before its first await");
    assert_eq!(sink.forwarded(), 0);
}

#[tokio::test(start_paused = true)]
async fn noop_base_request_sink_counts_forwarded_topics() {
    let sink = NoopBaseRequestSink::default();
    assert_eq!(sink.forwarded(), 0);
    sink.forward(DataHubTopic::MarketBook(figi(1)));
    sink.forward(DataHubTopic::MarketBook(figi(1)));
    assert_eq!(sink.forwarded(), 2);

    // Through the pump: one book topic per subscribe, each counted once.
    let (_clock, broker) = small_book_rig();
    let sink = Arc::new(NoopBaseRequestSink::new());
    let pump = spawn_pump(&broker, sink.clone());
    for n in [4, 5, 6] {
        broker
            .subscribe_topic(
                &DataHubTopic::MarketBook(figi(n)).to_string(),
                Collect::new(),
            )
            .unwrap();
    }
    settle().await;
    assert_eq!(sink.forwarded(), 3);
    broker.close();
    pump.await.unwrap();
}
