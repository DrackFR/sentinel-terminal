//! Sentinel desktop shell (Tauri 2).
//!
//! SPEC-0006: the single DataHub pub/sub with tick-coalescing rings ([`datahub`]),
//! `tauri-specta` typed control commands ([`commands`], `src/ipc/bindings.ts`) and the
//! binary Apache Arrow IPC bridge ([`arrow_ipc`]). This crate never depends on
//! `sentinel-providers`, on HTTP/WS clients or on DB drivers (Rule S1): producers reach the
//! DataHub only through `sentinel-core` traits.

pub mod arrow_ipc;
pub mod commands;
pub mod datahub;
pub mod host;
pub mod ipc_error;
pub mod state;
pub mod windows;

use std::path::Path;

use specta_typescript::Typescript;
use tauri::webview::{PageLoadEvent, PageLoadPayload};
use tauri::{generate_handler, Manager, Runtime, Webview};
use tauri_specta::collect_commands;

pub use commands::health::{health_snapshot, BootHealth};
pub use ipc_error::IpcError;
pub use state::{AppState, StorageHandles};

/// Single list of control commands shared by `collect_commands!` (bindings),
/// `generate_handler!` (registration) and `control_command_names()`.
macro_rules! with_control_commands {
    ($cb:ident $(, $arg:tt)*) => {
        $cb!(
            $($arg,)*
            plain: [
                commands::health::boot_health,
                commands::datahub::unsubscribe_topic,
                commands::datahub::set_coalesce_interval_ms,
                commands::identity::resolve_identity,
                commands::identity::parse_and_resolve_command,
                commands::storage::get_storage_health,
                commands::workspace::get_workspace_layout,
                commands::workspace::save_workspace_layout,
                commands::byok::list_byok_metadata,
                commands::host::host_status,
                commands::host::host_restart,
                commands::host::vault_unlock,
                commands::host::vault_lock,
                commands::host::byok_put_secret,
                commands::host::byok_delete_secret,
                commands::host::reset_quota_ledger,
                commands::host::set_provider_opt_in,
                commands::host::request_ohlcv_sync,
                commands::host::request_fundamentals_sync,
                commands::host::request_macro_sync,
                commands::storage::macro_catalog,
                commands::personalbb::personalbb_scan,
                commands::personalbb::personalbb_import,
                commands::windows::get_detached_window,
                commands::windows::list_detached_windows,
                commands::windows::take_pending_redocks,
                commands::utility::host_utility_call,
            ],
            runtime: [
                commands::windows::detach_panel,
                commands::windows::update_detached_panel,
                commands::windows::redock_panel,
                commands::windows::show_main_window,
                commands::windows::broadcast_link_group,
                commands::windows::broadcast_appearance,
                commands::windows::snap_detached_window,
                commands::windows::quit_app,
            ]
        )
    };
}

macro_rules! invoke_collect {
    (($rt:ty), plain: [$($($p:ident)::+),* $(,)?], runtime: [$($($r:ident)::+),* $(,)?]) => {
        collect_commands![
            $($($p)::+,)*
            $($($r)::+::<$rt>,)*
        ]
    };
}

macro_rules! invoke_register {
    (plain: [$($($p:ident)::+),* $(,)?], runtime: [$($($r:ident)::+),* $(,)?]) => {
        generate_handler![
            $($($p)::+,)*
            $($($r)::+,)*
            commands::datahub::subscribe_topic,
            commands::storage::fetch_ohlcv_arrow,
            commands::storage::fetch_macro_pit_arrow,
            commands::storage::fetch_dataset_arrow,
            commands::storage::fetch_macro_vintages_arrow,
            commands::storage::fetch_macro_monitor_arrow,
            commands::storage::fetch_econ_calendar_arrow
        ]
    };
}

macro_rules! invoke_control_paths {
    (plain: [$($($p:ident)::+),* $(,)?], runtime: [$($($r:ident)::+),* $(,)?]) => {
        vec![$(stringify!($($p)::+),)* $(stringify!($($r)::+),)*]
    };
}

macro_rules! invoke_registered_paths {
    (plain: [$($($p:ident)::+),* $(,)?], runtime: [$($($r:ident)::+),* $(,)?]) => {
        vec![
            $(stringify!($($p)::+),)*
            $(stringify!($($r)::+),)*
            stringify!(commands::datahub::subscribe_topic),
            stringify!(commands::storage::fetch_ohlcv_arrow),
            stringify!(commands::storage::fetch_macro_pit_arrow),
            stringify!(commands::storage::fetch_dataset_arrow),
            stringify!(commands::storage::fetch_macro_vintages_arrow),
            stringify!(commands::storage::fetch_macro_monitor_arrow),
            stringify!(commands::storage::fetch_econ_calendar_arrow),
        ]
    };
}

fn last_segment(path: &'static str) -> &'static str {
    path.rsplit("::").next().unwrap_or(path).trim()
}

/// Names of every handler registered in `generate_handler!`.
#[must_use]
pub fn registered_command_names() -> Vec<&'static str> {
    with_control_commands!(invoke_registered_paths)
        .into_iter()
        .map(last_segment)
        .collect()
}

/// Names of the specta-collected control commands (the TS `CONTROL_COMMANDS`).
#[must_use]
pub fn control_command_names() -> Vec<&'static str> {
    with_control_commands!(invoke_control_paths)
        .into_iter()
        .map(last_segment)
        .collect()
}

/// The tauri-specta builder: typed control commands plus the binary-command DTOs.
#[must_use]
pub fn specta_builder() -> tauri_specta::Builder<tauri::Wry> {
    tauri_specta::Builder::<tauri::Wry>::new()
        .commands(with_control_commands!(invoke_collect, (tauri::Wry)))
        .typ::<commands::datahub::SubscriptionHandleDto>()
        .typ::<commands::storage::OhlcvArrowArgs>()
        .typ::<commands::storage::MacroPitArrowArgs>()
        .typ::<commands::storage::DatasetArrowArgs>()
        .typ::<commands::storage::MacroVintagesArrowArgs>()
        .typ::<commands::storage::MacroMonitorArrowArgs>()
        .typ::<commands::storage::EconCalendarArrowArgs>()
        .typ::<datahub::FrameHeaderDto>()
        .typ::<IpcError>()
}

/// Writes the TypeScript bindings (BigInt behavior left at `Fail`).
///
/// # Errors
///
/// Any exporter or I/O failure.
pub fn export_bindings(path: &Path) -> Result<(), specta_typescript::Error> {
    specta_builder().export(Typescript::default(), path)
}

/// Registers every command and the setup hook on `builder` (used by [`run`] and by
/// `tauri::test` tests).
///
/// When the builder does not already manage an [`AppState`], setup creates one, starts the
/// DataHub cadence loop and the base-request pump (SPEC-0006 A6.1, no-op sink until A4), and
/// opens storage under the app data directory in the background (commands answer
/// `NotReady` until then). A pre-managed `AppState` (tests) is used as is.
pub fn build_app<R: Runtime>(builder: tauri::Builder<R>) -> tauri::Builder<R> {
    builder
        .invoke_handler(with_control_commands!(invoke_register))
        .on_page_load(release_page_subscriptions)
        .on_window_event(windows::handle_window_event)
        .setup(|app| {
            setup(app)?;
            Ok(())
        })
}

/// A page that starts loading (reload or navigation) orphans every DataHub subscription
/// of its WebView: the old page's `Channel`s still accept sends, so the broker would never
/// see a failure (SPEC-0006 §4.2.1 auto-unsubscribe).
///
/// Not reachable from `tauri::test` (`MockRuntime` fires no page-load events); the event
/// filter is unit-tested through [`releases_page_subscriptions`] and the hook itself is
/// verified by a manual reload in a dev build (`SENTINEL_LOOPBACK=1`).
fn release_page_subscriptions<R: Runtime>(webview: &Webview<R>, payload: &PageLoadPayload<'_>) {
    if !releases_page_subscriptions(payload.event()) {
        return;
    }
    if let Some(state) = webview.try_state::<AppState>() {
        let _ = state.broker.unsubscribe_owner(webview.label());
    }
}

/// Whether a page-load `event` releases the WebView's DataHub subscriptions.
///
/// Only `Started` does. wry 0.58 emits it once the new document has committed and before
/// its scripts run on every backend (WebView2 `ContentLoading`, WKWebView
/// `didCommitNavigation`, webkitgtk `LoadEvent::Committed`), so a cancelled or failed
/// navigation keeps the live page's sinks and the new page's subscriptions are never
/// released. `Finished` would fire after the new page has subscribed and release its live
/// sinks. Re-check this mapping when bumping wry.
fn releases_page_subscriptions(event: PageLoadEvent) -> bool {
    event == PageLoadEvent::Started
}

fn setup<R: Runtime>(app: &mut tauri::App<R>) -> Result<(), Box<dyn std::error::Error>> {
    if app.try_state::<AppState>().is_some() {
        return Ok(());
    }
    app.manage(AppState::default());
    let Some(state) = app.try_state::<AppState>() else {
        return Err(Box::new(IpcError::internal("app_state")));
    };
    let broker = state.broker.clone();
    tauri::async_runtime::spawn(broker.clone().run());
    tauri::async_runtime::spawn(datahub::run_base_request_pump(
        broker.clone(),
        std::sync::Arc::new(datahub::NoopBaseRequestSink::new()),
    ));
    // SPEC-0006 A4.5: forward panel demand to the host and publish its live envelopes.
    tauri::async_runtime::spawn(host::datahub_bridge::run_datahub_bridge(
        broker.clone(),
        state.host.clone(),
    ));
    #[cfg(debug_assertions)]
    if std::env::var_os("SENTINEL_LOOPBACK").is_some_and(|v| v == "1") {
        tauri::async_runtime::spawn(dev_loopback(broker));
    }
    #[cfg(debug_assertions)]
    let checkout = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .ancestors()
        .nth(3); // repo root
    #[cfg(not(debug_assertions))]
    let checkout: Option<&'static std::path::Path> = None;
    let handle = app.handle().clone();
    tauri::async_runtime::spawn(async move {
        let config = match sentinel_storage::StorageConfig::for_desktop(checkout) {
            Ok(config) => config,
            Err(error) => {
                tracing::error!(target: "sentinel::desktop", %error, "storage profile refused");
                return;
            }
        };
        match StorageHandles::open(&config).await {
            Ok(handles) => {
                let state_store = handles.state.clone();
                if let Some(state) = handle.try_state::<AppState>() {
                    let _ = state.profile.set(config.profile());
                    let _ = state.storage.set(handles);
                    tracing::info!(target: "sentinel::desktop", "storage ready");
                    // SPEC-0006 A4.1.2: the host starts only after storage opened (every
                    // migration ran under the exclusive lock), with exactly the profile
                    // and data root the desktop resolved.
                    // SPEC-0006 A4.2.4: one host identity port, attached exactly once
                    // after the first successful handshake.
                    let app = handle.clone();
                    host::identity::install_on_first_ready(&state.host, move |port| {
                        if let Some(state) = app.try_state::<AppState>() {
                            if commands::identity::attach_identity_port(&state, port).is_err() {
                                tracing::warn!(target: "sentinel::desktop", "identity port already attached");
                            }
                        }
                    });
                    host::Supervisor::new().start(
                        state.host.clone(),
                        host::supervisor::HostLaunch {
                            profile: config.profile().to_string(),
                            data_root: config.data_root.clone(),
                        },
                    );
                }
                let _ = windows::restore_detached_windows(&handle, &state_store).await;
            }
            Err(error) => {
                tracing::error!(target: "sentinel::desktop", %error, "storage failed to open");
                if let Some(state) = handle.try_state::<AppState>() {
                    state
                        .host
                        .set_state(host::HostStateDto::Disabled, Some("storage_not_ready"));
                }
            }
        }
    });
    Ok(())
}

/// Bound on how long app exit waits for the host (SPEC-0006 A4.1.3: never more than 3 s).
const HOST_EXIT_BOUND: std::time::Duration = std::time::Duration::from_secs(3);

/// `RunEvent::ExitRequested`: sends `host.shutdown` and waits at most [`HOST_EXIT_BOUND`].
fn on_run_event<R: Runtime>(app: &tauri::AppHandle<R>, event: &tauri::RunEvent) {
    if let tauri::RunEvent::ExitRequested { .. } = event {
        if let Some(state) = app.try_state::<AppState>() {
            state.windows.mark_quitting();
            let host = state.host.clone();
            let app_handle = app.clone();
            tauri::async_runtime::block_on(async move {
                windows::persist_current(&app_handle).await;
                host.shutdown(HOST_EXIT_BOUND).await;
            });
        }
    }
}

/// Dev-only synthetic feed (`SENTINEL_LOOPBACK=1`, debug builds): ~500 ticks/s on the 12
/// loopback topics. Never compiled into release builds.
#[cfg(debug_assertions)]
async fn dev_loopback(broker: datahub::DataHubBroker) {
    datahub::loopback::run_dev_feed(broker).await;
}

/// Builds and runs the Tauri application.
///
/// # Errors
///
/// Returns the underlying [`tauri::Error`] if the runtime fails to start.
pub fn run() -> Result<(), tauri::Error> {
    let app = build_app(tauri::Builder::default()).build(tauri::generate_context!())?;
    app.run(|handle, event| on_run_event(handle, &event));
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_handler_is_collected_or_binary() {
        let control = control_command_names();
        let binary = commands::BINARY_COMMANDS;
        for name in registered_command_names() {
            assert!(
                control.contains(&name) ^ binary.contains(&name),
                "{name} must be exactly one of control / binary"
            );
        }
        assert_eq!(
            registered_command_names().len(),
            control.len() + binary.len()
        );
        assert_eq!(control.len(), 35);
    }

    #[test]
    fn only_a_started_page_load_releases_subscriptions() {
        assert!(releases_page_subscriptions(PageLoadEvent::Started));
        assert!(!releases_page_subscriptions(PageLoadEvent::Finished));
    }
}
