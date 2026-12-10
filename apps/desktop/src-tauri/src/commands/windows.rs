//! Typed Tauri commands for detached Launchpad windows (SPEC-0020 A8).

use tauri::{AppHandle, Emitter, EventTarget, Manager, Runtime, State};

use crate::ipc_error::IpcError;
use crate::state::AppState;
use crate::windows::{
    collect_monitors, emit_detached_changed, ensure_main_window, is_detached_label,
    persist_current, snap_now, spawn_detached_window, validate_appearance_event,
    validate_link_group_event, window_title_for_panel, AppearanceEventDto, DetachedPanelDto,
    DetachedWindowDto, LinkGroupEventDto, WindowRectDto, EVENT_APPEARANCE, EVENT_LINK_GROUP,
    EVENT_REDOCK_PANEL, MAIN_WINDOW_LABEL,
};

fn checked_detached_id(id: &str) -> Result<&str, IpcError> {
    if !is_detached_label(id) {
        return Err(IpcError::invalid_argument(
            "id",
            "must be a detached window label",
        ));
    }
    Ok(id)
}

/// Detaches a panel into its own frameless peer OS window and persists the detached layout.
///
/// # Errors
///
/// [`IpcError::InvalidArgument`] or [`IpcError::Internal`].
#[tauri::command]
#[specta::specta]
pub async fn detach_panel<R: Runtime>(
    app: AppHandle<R>,
    state: State<'_, AppState>,
    panel: DetachedPanelDto,
    rect: Option<WindowRectDto>,
) -> Result<DetachedWindowDto, IpcError> {
    let monitors = collect_monitors(&app);
    let entry = state.windows.register_new(panel, rect, &monitors)?;
    if let Err(err) = spawn_detached_window(&app, &entry) {
        let _ = state.windows.remove(&entry.id);
        return Err(err);
    }
    persist_current(&app).await;
    emit_detached_changed(&app);
    Ok(entry)
}

/// Returns the panel state and rect for detached window `id`, or `None` if unknown.
///
/// # Errors
///
/// [`IpcError::InvalidArgument`] for a malformed window id.
#[tauri::command]
#[specta::specta]
pub fn get_detached_window(
    state: State<'_, AppState>,
    id: String,
) -> Result<Option<DetachedWindowDto>, IpcError> {
    let id = checked_detached_id(&id)?;
    Ok(state.windows.get(id))
}

/// Lists all currently tracked detached Launchpad windows.
#[tauri::command]
#[specta::specta]
pub fn list_detached_windows(state: State<'_, AppState>) -> Vec<DetachedWindowDto> {
    state.windows.list()
}

/// Updates the persisted panel payload and OS window title for detached window `id`.
///
/// # Errors
///
/// [`IpcError::InvalidArgument`] if `id` is unknown or `panel` is invalid.
#[tauri::command]
#[specta::specta]
pub async fn update_detached_panel<R: Runtime>(
    app: AppHandle<R>,
    state: State<'_, AppState>,
    id: String,
    panel: DetachedPanelDto,
) -> Result<(), IpcError> {
    let id = checked_detached_id(&id)?;
    let updated = state.windows.update_panel(id, panel)?;
    if !updated {
        return Err(IpcError::invalid_argument("id", "unknown detached window"));
    }
    if let Some(entry) = state.windows.get(id) {
        if let Some(win) = app.get_webview_window(id) {
            let _ = win.set_title(&window_title_for_panel(&entry.panel));
        }
    }
    persist_current(&app).await;
    Ok(())
}

/// Re-docks detached window `id` back into the main Launchpad, reopening `main` if closed.
///
/// # Errors
///
/// [`IpcError::InvalidArgument`] or [`IpcError::Internal`].
#[tauri::command]
#[specta::specta]
pub async fn redock_panel<R: Runtime>(
    app: AppHandle<R>,
    state: State<'_, AppState>,
    id: String,
) -> Result<DetachedPanelDto, IpcError> {
    let id = checked_detached_id(&id)?;
    let Some(entry) = state.windows.remove(id) else {
        return Err(IpcError::invalid_argument("id", "unknown detached window"));
    };
    let created_main = ensure_main_window(&app)?;
    if created_main {
        state.windows.push_pending_redock(entry.panel.clone());
    } else {
        let _ = app.emit_to(
            EventTarget::window(MAIN_WINDOW_LABEL),
            EVENT_REDOCK_PANEL,
            &entry.panel,
        );
    }
    persist_current(&app).await;
    emit_detached_changed(&app);
    if let Some(win) = app.get_webview_window(id) {
        let _ = win.close();
    }
    Ok(entry.panel)
}

/// Drains panels queued for re-dock while the main window was reopening.
#[tauri::command]
#[specta::specta]
pub fn take_pending_redocks(state: State<'_, AppState>) -> Vec<DetachedPanelDto> {
    state.windows.take_pending_redocks()
}

/// Shows and focuses the main Launchpad window, recreating it if previously closed. Async on
/// purpose: building a webview window inside a sync command deadlocks on Windows.
///
/// # Errors
///
/// [`IpcError::Internal`] if creating the main window fails.
#[tauri::command]
#[specta::specta]
pub async fn show_main_window<R: Runtime>(app: AppHandle<R>) -> Result<(), IpcError> {
    let _ = ensure_main_window(&app)?;
    Ok(())
}

/// Broadcasts a link-group security change from Rust to every open peer window (Rule S4).
///
/// # Errors
///
/// [`IpcError::InvalidArgument`] if the event fields fail validation.
#[tauri::command]
#[specta::specta]
pub fn broadcast_link_group<R: Runtime>(
    app: AppHandle<R>,
    event: LinkGroupEventDto,
) -> Result<(), IpcError> {
    let valid = validate_link_group_event(&event)?;
    let _ = app.emit(EVENT_LINK_GROUP, &valid);
    Ok(())
}

/// Broadcasts an appearance change (theme, fonts, widget style) from Rust to every open window (Rule S4).
///
/// # Errors
///
/// [`IpcError::InvalidArgument`] if the event fields fail validation.
#[tauri::command]
#[specta::specta]
pub fn broadcast_appearance<R: Runtime>(
    app: AppHandle<R>,
    event: AppearanceEventDto,
) -> Result<(), IpcError> {
    validate_appearance_event(&event)?;
    let _ = app.emit(EVENT_APPEARANCE, &event);
    Ok(())
}

/// Magnetically snaps detached window `id` to its monitor edges and peer detached windows.
///
/// # Errors
///
/// [`IpcError::InvalidArgument`] for an invalid window id.
#[tauri::command]
#[specta::specta]
pub fn snap_detached_window<R: Runtime>(
    app: AppHandle<R>,
    id: String,
) -> Result<Option<WindowRectDto>, IpcError> {
    let id = checked_detached_id(&id)?;
    Ok(snap_now(&app, id))
}

/// Cleanly exits Sentinel while preserving all currently open detached windows for next launch.
#[tauri::command]
#[specta::specta]
pub async fn quit_app<R: Runtime>(
    app: AppHandle<R>,
    state: State<'_, AppState>,
) -> Result<(), IpcError> {
    state.windows.mark_quitting();
    persist_current(&app).await;
    app.exit(0);
    Ok(())
}
