//! SPEC-0006 §4.2.4 / §7 freshness watchdog: `ManualClock` + `tokio::time::pause`, the real
//! cadence loop, thresholds read from `TopicPolicy::for_topic` only.
#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;

use std::sync::Arc;
use std::time::Duration;

use common::*;
use sentinel_core::{
    DataHubTopic, FreshnessBadge, InstrumentKey, SeriesId, StreamState, TopicPolicy,
};
use sentinel_desktop_lib::datahub::watchdog::{effective_badge, FreshnessView};
use sentinel_desktop_lib::datahub::{DataHubBroker, FrameKindDto, FreshnessCodeDto, ManualClock};

struct Rig {
    clock: Arc<ManualClock>,
    broker: DataHubBroker,
    sink: Arc<Collect>,
    topic: DataHubTopic,
    task: tokio::task::JoinHandle<()>,
}

async fn rig(topic: DataHubTopic) -> Rig {
    let clock = Arc::new(ManualClock::from_unix_ns(T0));
    let broker = DataHubBroker::new(clock.clone());
    let sink = Collect::new();
    broker
        .subscribe_topic(&topic.to_string(), sink.clone())
        .unwrap();
    let task = tokio::spawn(broker.clone().run());
    Rig {
        clock,
        broker,
        sink,
        topic,
        task,
    }
}

impl Rig {
    /// Moves the wall clock and the paused tokio clock together; the cadence loop runs.
    async fn step(&self, by: Duration) {
        self.clock.advance(by);
        tokio::time::sleep(by).await;
        tokio::time::sleep(Duration::from_millis(32)).await;
        self.clock.advance(Duration::from_millis(32));
    }

    fn now(&self) -> i64 {
        self.clock.unix_ns()
    }

    async fn stop(self) {
        self.broker.close();
        self.task.await.unwrap();
    }
}

#[tokio::test(start_paused = true)]
async fn silence_beyond_policy_flips_a_streaming_topic_to_s_via_a_freshness_frame() {
    let f = figi(1);
    let rig = rig(DataHubTopic::MarketQuote(f.clone())).await;
    let limit = TopicPolicy::for_topic(&rig.topic)
        .freshness
        .silence_stale_after
        .unwrap();
    assert_eq!(limit, Duration::from_secs(30));
    rig.sink.take();
    rig.broker
        .accept(env(
            rig.topic.clone(),
            1,
            rig.now(),
            quote(&f, rig.now() - MS, 1.0),
        ))
        .unwrap();
    rig.step(Duration::from_millis(16)).await;
    let frames = rig.sink.take();
    assert_eq!(frames.len(), 1);
    assert_eq!(
        (frames[0].0.kind, frames[0].0.code),
        (FrameKindDto::Quote, FreshnessCodeDto::A)
    );
    // Just under the limit: still A, no frame.
    rig.step(limit - Duration::from_millis(200)).await;
    assert!(rig.sink.take().is_empty());
    assert_eq!(
        rig.broker.topic_badge(&rig.topic),
        Some(FreshnessBadge::Live)
    );
    // Past the limit: one freshness-only frame with S.
    rig.step(Duration::from_millis(500)).await;
    let frames = rig.sink.take();
    assert_eq!(frames.len(), 1, "exactly one transition frame");
    let (h, batches) = &frames[0];
    assert_eq!(h.kind, FrameKindDto::Freshness);
    assert_eq!(h.code, FreshnessCodeDto::S);
    assert_eq!(h.rows, 0);
    assert_eq!(batches[0].num_rows(), 0);
    assert_eq!(h.seq, "1");
    // No repeat while the badge stays S.
    rig.step(Duration::from_secs(5)).await;
    assert!(rig.sink.take().is_empty());
    rig.stop().await;
}

#[tokio::test(start_paused = true)]
async fn status_live_keepalives_keep_a_quiet_topic_at_a_for_five_minutes() {
    let key = venue("venue-a:BTC-PERP");
    let rig = rig(DataHubTopic::PerpTrade(key.clone())).await;
    rig.sink.take();
    rig.broker
        .accept(env(
            rig.topic.clone(),
            1,
            rig.now(),
            trade(InstrumentKey::Venue(key.clone()), rig.now() - MS, 100.0),
        ))
        .unwrap();
    let mut seq = 1;
    for _ in 0..30 {
        rig.step(Duration::from_secs(10) - Duration::from_millis(32))
            .await;
        seq += 1;
        rig.broker
            .accept(env(
                rig.topic.clone(),
                seq,
                rig.now(),
                status(InstrumentKey::Venue(key.clone()), StreamState::Live),
            ))
            .unwrap();
    }
    rig.step(Duration::from_millis(16)).await;
    let frames = rig.sink.take();
    assert!(rig.now() - T0 >= 300 * SEC, "five minutes simulated");
    assert!(!frames.is_empty());
    assert!(
        frames.iter().all(|(h, _)| h.code == FreshnessCodeDto::A),
        "{:?}",
        frames
            .iter()
            .map(|(h, _)| (h.kind, h.code))
            .collect::<Vec<_>>()
    );
    assert!(frames
        .iter()
        .all(|(h, _)| h.kind != FrameKindDto::Freshness));
    assert_eq!(
        rig.broker.topic_badge(&rig.topic),
        Some(FreshnessBadge::Live)
    );
    // updatedAtUtc is the newest *data* timestamp: Status carries none.
    assert_eq!(
        frames.last().unwrap().0.updated_at_utc,
        "2025-12-31T23:59:59.999Z"
    );
    rig.stop().await;
}

#[tokio::test(start_paused = true)]
async fn a_61_second_delivery_delay_yields_l() {
    let f = figi(2);
    let rig = rig(DataHubTopic::MarketQuote(f.clone())).await;
    rig.sink.take();
    rig.broker
        .accept(env(
            rig.topic.clone(),
            1,
            rig.now(),
            quote(&f, rig.now() - 61 * SEC, 1.0),
        ))
        .unwrap();
    rig.step(Duration::from_millis(16)).await;
    let frames = rig.sink.take();
    assert_eq!(frames.len(), 1);
    assert_eq!(frames[0].0.code, FreshnessCodeDto::L);
    assert_eq!(
        rig.broker.topic_badge(&rig.topic),
        Some(FreshnessBadge::DelayedShort)
    );
    rig.stop().await;
}

#[tokio::test(start_paused = true)]
async fn a_never_published_topic_reports_s_with_an_epoch_timestamp() {
    let rig = rig(DataHubTopic::MarketTrade(figi(3))).await;
    let frames = rig.sink.take();
    assert_eq!(frames.len(), 1);
    let h = &frames[0].0;
    assert_eq!(
        (h.kind, h.code, h.rows),
        (FrameKindDto::Freshness, FreshnessCodeDto::S, 0)
    );
    assert_eq!(h.updated_at_utc, "1970-01-01T00:00:00Z");
    rig.step(Duration::from_secs(60)).await;
    assert!(rig.sink.take().is_empty(), "S stays S: no repeated frame");
    rig.stop().await;
}

#[test]
fn macro_pit_state_is_end_of_day_at_every_silence() {
    let topic = DataHubTopic::MacroPit(SeriesId::new("SYN.CPI.M").unwrap());
    let policy = TopicPolicy::for_topic(&topic).freshness;
    let view = FreshnessView {
        last_badge: Some(FreshnessBadge::Live),
        last_receipt_ns: Some(T0),
        data_delay: Some(Duration::ZERO),
        resync_required: false,
    };
    for silence_s in [0_i64, 1, 31, 3_600, 86_400, 365 * 86_400] {
        assert_eq!(
            effective_badge(&policy, &view, T0 + silence_s * SEC),
            FreshnessBadge::DelayedEod,
            "{silence_s}"
        );
    }
    assert_eq!(FreshnessBadge::DelayedEod.symbol(), "*");
}

#[test]
fn no_threshold_literal_is_hard_coded_in_datahub() {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/datahub");
    let forbidden = [
        "30",
        "60",
        "1200",
        "1_200",
        "30_000",
        "60_000",
        "1_200_000",
        "from_secs",
        "from_mins",
        "LIVE_MAX",
        "DELAYED_SHORT_MAX",
        "STREAM_SILENCE_STALE_AFTER",
        "STREAMING",
        "POLLED",
        "END_OF_DAY",
    ];
    let mut scanned = 0;
    for entry in std::fs::read_dir(&dir).unwrap() {
        let path = entry.unwrap().path();
        let text = std::fs::read_to_string(&path).unwrap();
        // Production part only: unit tests may name policies explicitly.
        let prod = text.split("#[cfg(test)]").next().unwrap();
        let hits: Vec<&str> = prod
            .split(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))
            .filter(|tok| forbidden.contains(tok))
            .collect();
        assert!(hits.is_empty(), "{}: {hits:?}", path.display());
        scanned += 1;
    }
    assert_eq!(
        scanned, 8,
        "mod, broker, ring_buffer, watchdog, frame, loopback, clock, base_request_pump"
    );
}
