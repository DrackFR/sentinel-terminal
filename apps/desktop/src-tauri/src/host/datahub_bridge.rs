//! The live DataHub bridge between the desktop broker and the host (SPEC-0006 A4.5,
//! 2026-12-10).
//!
//! * **Demand.** Panels subscribe to the broker only (Rule S4). This task forwards the
//!   broker's topic demand to the host: `datahub.subscribe` when a topic gets its first
//!   WebView subscriber (`0 → 1`), `datahub.unsubscribe` when its last one leaves
//!   (`1 → 0`). It reconciles on every broker demand change and every
//!   [`RECONCILE_EVERY`], so a failed call is retried.
//! * **Replay.** Every successful (re)attach of a host connection bumps
//!   [`HostHandle::generation`]; the bridge then forgets what it forwarded and
//!   re-subscribes every demanded topic on the new connection.
//! * **Envelopes.** Host pushes arrive through the SHP1 client's push sink and are
//!   published into the broker by [`HostHandle::set_datahub_sink`] (the broker's
//!   `BrokerPublisher`, which validates and applies the sequence check). The broker's
//!   per-topic `TopicPolicy` coalesces them and its watchdog turns a silent topic `S`.

use std::collections::HashSet;
use std::time::Duration;

use sentinel_core::shp1::{ControlOp, DataHubSubscriptionReq, DataHubSubscriptionResp};
use sentinel_core::DataHubTopic;

use super::HostHandle;
use crate::datahub::DataHubBroker;

/// Fallback reconcile period (retries a failed forward without a demand change).
pub const RECONCILE_EVERY: Duration = Duration::from_secs(2);

/// Whether the host may feed `topic`. `macro:pit:*` (served through datasets) and
/// `provider:health:*` (host events) never travel as forwarded demand.
#[must_use]
pub fn host_fed(topic: &DataHubTopic) -> bool {
    !matches!(
        topic,
        DataHubTopic::MacroPit(_) | DataHubTopic::ProviderHealth(_)
    )
}

/// Runs until the broker closes.
pub async fn run_datahub_bridge(broker: DataHubBroker, host: HostHandle) {
    host.set_datahub_sink(std::sync::Arc::new(broker.publisher()));
    let mut generation = host.generation();
    let mut forwarded: HashSet<DataHubTopic> = HashSet::new();
    loop {
        if broker.is_closed() {
            return;
        }
        if generation.has_changed().unwrap_or(false) {
            generation.mark_unchanged();
            // A new host connection holds nothing yet: replay everything.
            forwarded.clear();
        }
        reconcile(&broker, &host, &mut forwarded).await;
        tokio::select! {
            () = broker.demand_notified() => {}
            changed = generation.changed() => {
                if changed.is_err() {
                    return;
                }
                forwarded.clear();
            }
            () = tokio::time::sleep(RECONCILE_EVERY) => {}
        }
    }
}

/// One pass: subscribe what is demanded and not forwarded, unsubscribe what is forwarded
/// and no longer demanded. Stops at the first host failure (retried next pass).
async fn reconcile(broker: &DataHubBroker, host: &HostHandle, forwarded: &mut HashSet<DataHubTopic>) {
    let wanted: HashSet<DataHubTopic> = broker
        .demanded_topics()
        .into_iter()
        .filter(host_fed)
        .collect();
    let mut add: Vec<&DataHubTopic> = wanted.difference(forwarded).collect();
    add.sort_by_key(|t| t.to_string());
    let mut gained = Vec::new();
    for topic in add {
        let req = DataHubSubscriptionReq {
            topic: topic.to_string(),
        };
        match host
            .call::<_, DataHubSubscriptionResp>(ControlOp::DataHubSubscribe, &req)
            .await
        {
            Ok(resp) => {
                if let Some(reason) = resp.reason.as_deref() {
                    tracing::debug!(target: "sentinel::host", reason, "topic has no host producer");
                }
                gained.push(topic.clone());
            }
            Err(_) => break,
        }
    }
    forwarded.extend(gained);
    let gone: Vec<DataHubTopic> = forwarded.difference(&wanted).cloned().collect();
    for topic in gone {
        let req = DataHubSubscriptionReq {
            topic: topic.to_string(),
        };
        // Released locally whatever the answer: a host that is gone holds nothing, and a
        // reconnect replays only what is still wanted.
        let _ = host
            .call::<_, DataHubSubscriptionResp>(ControlOp::DataHubUnsubscribe, &req)
            .await;
        forwarded.remove(&topic);
    }
}
