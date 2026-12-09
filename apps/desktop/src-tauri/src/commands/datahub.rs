//! DataHub commands (SPEC-0006 §4.2, §4.3): `subscribe_topic` (binary, `SNF1` frames over a
//! `Channel`), `unsubscribe_topic` and `set_coalesce_interval_ms` (typed control).

use std::sync::Arc;

use serde::{Deserialize, Serialize};
use specta::Type;
use tauri::ipc::{Channel, InvokeResponseBody};
use tauri::{Runtime, State, Webview};

use crate::datahub::FrameSink;
use crate::ipc_error::IpcError;
use crate::state::AppState;

/// Handle of a live WebView subscription.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct SubscriptionHandleDto {
    pub handle_id: u32,
    pub topic: String,
}

/// Raw-bytes channel sink: the WebView receives each frame as an `ArrayBuffer`.
struct ChannelSink(Channel<InvokeResponseBody>);

impl FrameSink for ChannelSink {
    fn send_frame(&self, frame: Vec<u8>) -> bool {
        self.0.send(InvokeResponseBody::Raw(frame)).is_ok()
    }
}

/// Subscribes to a canonical DataHub topic; frames arrive on `on_frame` (binary command,
/// hand-typed wrapper in `src/ipc/datahub_client.ts`).
///
/// The subscription is owned by the calling WebView: a `Channel` send keeps succeeding
/// after a reload, so the page-load hook in `build_app` releases the WebView's
/// subscriptions through [`crate::datahub::DataHubBroker::unsubscribe_owner`]. The injected
/// `webview` argument does not change the JS payload.
///
/// # Errors
///
/// [`IpcError::InvalidTopic`] for a non-canonical or over-long topic.
#[tauri::command]
pub fn subscribe_topic<R: Runtime>(
    webview: Webview<R>,
    state: State<'_, AppState>,
    topic: String,
    on_frame: Channel<InvokeResponseBody>,
) -> Result<SubscriptionHandleDto, IpcError> {
    let handle_id = state.broker.subscribe_topic_for(
        webview.label(),
        &topic,
        Arc::new(ChannelSink(on_frame)),
    )?;
    Ok(SubscriptionHandleDto { handle_id, topic })
}

/// Cancels a subscription.
///
/// # Errors
///
/// [`IpcError::UnknownSubscription`] for an unknown handle.
#[tauri::command]
#[specta::specta]
pub fn unsubscribe_topic(state: State<'_, AppState>, handle_id: u32) -> Result<(), IpcError> {
    state.broker.unsubscribe_topic(handle_id)
}

/// Sets the global flush cadence: `16` (60 Hz, default) or `8` (120 Hz).
///
/// # Errors
///
/// [`IpcError::InvalidCoalesceInterval`] for any other value.
#[tauri::command]
#[specta::specta]
pub fn set_coalesce_interval_ms(
    state: State<'_, AppState>,
    interval_ms: u16,
) -> Result<(), IpcError> {
    state.broker.set_cadence_ms(interval_ms)
}
