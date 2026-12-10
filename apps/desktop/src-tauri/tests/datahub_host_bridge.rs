//! SPEC-0006 A4.5 (2026-12-10): the live DataHub bridge against an in-process fake host
//! built from `sentinel_core::shp1` (never `sentinel-host`). A panel subscription makes
//! the bridge send `datahub.subscribe`; an envelope the host pushes reaches the panel's
//! frame sink through the broker; the last unsubscribe sends `datahub.unsubscribe`; a
//! host restart replays the demand on the new connection.
#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;

use std::sync::Arc;
use std::time::Duration;

use common::fake_host::{attach_fake, connected, Answer, FakeHost, Script};
use common::{env, figi, quote, Collect};
use sentinel_core::shp1::DataHubEnvelopeDto;
use sentinel_core::{DataHubTopic, ProviderId};
use sentinel_desktop_lib::datahub::{DataHubBroker, FrameKindDto};
use sentinel_desktop_lib::host::datahub_bridge::{host_fed, run_datahub_bridge};
use serde_json::json;

fn script() -> Script {
    Arc::new(|op, payload| match op {
        "datahub.subscribe" | "datahub.unsubscribe" => Answer::Ok(json!({
            "topic": payload["topic"],
            "active_topics": u32::from(op == "datahub.subscribe"),
            "source": "yahoo",
        })),
        _ => Answer::Ok(json!({})),
    })
}

fn count(fake: &FakeHost, op: &str) -> usize {
    fake.seen
        .lock()
        .unwrap()
        .ops
        .iter()
        .filter(|o| o.as_str() == op)
        .count()
}

async fn until(what: &str, mut cond: impl FnMut() -> bool) {
    for _ in 0..200 {
        if cond() {
            return;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    panic!("timed out waiting for {what}");
}

fn now_ns() -> i64 {
    i64::try_from(jiff::Timestamp::now().as_nanosecond()).unwrap()
}

#[tokio::test]
async fn a_pushed_tick_reaches_the_panel_and_demand_follows_subscriptions() {
    let (host, fake) = connected(script(), "pw").await;
    let broker = DataHubBroker::default();
    tokio::spawn(run_datahub_bridge(broker.clone(), host.clone()));

    let f = figi(7);
    let topic = format!("market:quote:{}", f.as_str());
    let panel = Collect::new();
    let id = broker.subscribe_topic(&topic, panel.clone()).unwrap();
    until("datahub.subscribe", || count(&fake, "datahub.subscribe") == 1).await;
    // A second panel on the same topic is not new demand (0 → 1 only).
    let other = Collect::new();
    let id2 = broker.subscribe_topic(&topic, other.clone()).unwrap();
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert_eq!(count(&fake, "datahub.subscribe"), 1);

    // The host pushes one quote envelope; the broker coalesces and flushes it.
    let now = now_ns();
    let mut envelope = env(
        DataHubTopic::MarketQuote(f.clone()),
        42,
        now,
        quote(&f, now - 1_000_000_000, 38.25),
    );
    envelope.source_provider = ProviderId::new("yahoo").unwrap();
    let dto = DataHubEnvelopeDto::try_from(&envelope).unwrap();
    panel.take();
    fake.envelopes
        .send(serde_json::to_string(&dto).unwrap())
        .unwrap();
    let mut got = None;
    for _ in 0..200 {
        broker.flush_tick();
        if let Some(frame) = panel
            .take()
            .into_iter()
            .find(|(h, _)| h.kind == FrameKindDto::Quote)
        {
            got = Some(frame);
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    let (header, batches) = got.expect("a quote frame from the host envelope");
    assert_eq!(header.topic, topic);
    assert_eq!(header.source_provider, "yahoo");
    assert_eq!(header.seq, "42");
    let last = batches[0]
        .column_by_name("last")
        .unwrap()
        .as_any()
        .downcast_ref::<arrow_array::Float64Array>()
        .unwrap()
        .value(0);
    assert_eq!(last, 38.25);
    assert_eq!(host.datahub_refused(), 0);

    // A malformed envelope is dropped by the client; the connection survives (the
    // unsubscribes below still reach the host).
    fake.envelopes
        .send(r#"{"topic":"market:quote:NOT-A-FIGI"}"#.to_owned())
        .unwrap();

    // The last panel leaving sends one unsubscribe.
    broker.unsubscribe_topic(id).unwrap();
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert_eq!(count(&fake, "datahub.unsubscribe"), 0, "one panel still open");
    broker.unsubscribe_topic(id2).unwrap();
    until("datahub.unsubscribe", || count(&fake, "datahub.unsubscribe") == 1).await;
    broker.close();
}

#[tokio::test]
async fn a_host_restart_replays_the_demand_on_the_new_connection() {
    let (host, first) = connected(script(), "pw").await;
    let broker = DataHubBroker::default();
    tokio::spawn(run_datahub_bridge(broker.clone(), host.clone()));
    let panel = Collect::new();
    let topic = format!("market:quote:{}", figi(9).as_str());
    broker.subscribe_topic(&topic, panel).unwrap();
    // macro:pit demand is desktop-only and never forwarded.
    broker
        .subscribe_topic("macro:pit:CPI_US", Collect::new())
        .unwrap();
    until("first subscribe", || count(&first, "datahub.subscribe") == 1).await;

    // Host restart: the supervisor detaches and attaches a fresh session.
    host.detach();
    let second = attach_fake(&host, script(), "pw").await;
    until("replayed subscribe", || count(&second, "datahub.subscribe") == 1).await;
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert_eq!(count(&second, "datahub.subscribe"), 1, "only the host-fed topic");
    assert!(!host_fed(&"macro:pit:CPI_US".parse().unwrap()));
    broker.close();
}

#[tokio::test]
async fn envelopes_without_a_subscriber_or_a_sink_are_refused_not_crashing() {
    // No bridge: the handle has no DataHub sink, so a pushed envelope is counted.
    let (host, fake) = connected(script(), "pw").await;
    let f = figi(3);
    let now = now_ns();
    let envelope = env(
        DataHubTopic::MarketQuote(f.clone()),
        1,
        now,
        quote(&f, now, 10.0),
    );
    let dto = DataHubEnvelopeDto::try_from(&envelope).unwrap();
    fake.envelopes
        .send(serde_json::to_string(&dto).unwrap())
        .unwrap();
    until("refused", || host.datahub_refused() == 1).await;
    // The connection survives: a control call still answers.
    let resp: serde_json::Value = host
        .call(sentinel_core::shp1::ControlOp::HealthPing, &json!({}))
        .await
        .unwrap();
    assert!(resp.is_object());
}
