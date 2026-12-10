//! Detached Launchpad windows: Rust-owned peer registry, multi-monitor geometry
//! repair and magnetic snapping, persistence via `StateStore`, and lifecycle rules
//! (SPEC-0020 A8; PersonalBB P-55 semantics, zero BroadcastChannel / leader election).

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Mutex;
use std::time::Duration;

use sentinel_storage::state::LayoutProfile;
use sentinel_storage::StateStore;
use serde::{Deserialize, Serialize};
use specta::Type;
use tauri::window::Color;
use tauri::{AppHandle, Emitter, Manager, Runtime, WebviewUrl, WebviewWindowBuilder};

use crate::ipc_error::IpcError;
use crate::state::{AppState, StorageHandles};

pub const MAIN_WINDOW_LABEL: &str = "main";
pub const DETACHED_LABEL_PREFIX: &str = "lp-";
pub const DETACHED_LAYOUT_KEY: &str = "detached_windows";
pub const DETACHED_SCHEMA: &str = "sentinel.detached_windows";
pub const DETACHED_SCHEMA_VERSION: u32 = 1;
pub const MAX_DETACHED_WINDOWS: usize = 12;

pub const MIN_DETACHED_WIDTH: u32 = 360;
pub const MIN_DETACHED_HEIGHT: u32 = 240;
pub const DEFAULT_DETACHED_WIDTH: u32 = 820;
pub const DEFAULT_DETACHED_HEIGHT: u32 = 560;
pub const DETACHED_CASCADE_STEP: i32 = 32;
pub const DETACHED_SNAP_REACH: i32 = 8;

const MIN_VISIBLE_W: i32 = 64;
const MIN_VISIBLE_H: i32 = 48;
const MAX_COORD: i32 = 32_768;
const MAX_DIM: u32 = 16_384;
const PERSIST_DEBOUNCE_MS: u64 = 250;
/// Quiet time after the last move before a detached window snaps to monitor/peer edges.
const SNAP_SETTLE_MS: u64 = 300;

pub const EVENT_REDOCK_PANEL: &str = "sentinel:redock-panel";
pub const EVENT_LINK_GROUP: &str = "sentinel:link-group";
/// Cross-window appearance change (Settings > Appearance), emitted by `broadcast_appearance`.
pub const EVENT_APPEARANCE: &str = "sentinel:appearance-changed";
/// Largest accepted appearance prefs JSON (bytes).
pub const MAX_APPEARANCE_JSON: usize = 256 * 1024;
pub const EVENT_DETACHED_CHANGED: &str = "sentinel:detached-changed";

const VALID_GROUPS: [&str; 5] = ["A", "B", "C", "D", "None"];

/// Logical CSS-pixel window rectangle on the virtual desktop (negative coords allowed for
/// secondary monitors to the left/above the primary monitor).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct WindowRectDto {
    pub x: i32,
    pub y: i32,
    pub w: u32,
    pub h: u32,
}

/// Usable monitor work area in logical CSS pixels.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct MonitorWorkArea {
    pub x: i32,
    pub y: i32,
    pub w: u32,
    pub h: u32,
}

/// Serializable panel identity + function state hosted inside a detached window.
/// Freshness is never persisted (Rule D5); every restored panel starts pending/STALE.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct DetachedPanelDto {
    pub command_code: String,
    pub invoked_code: String,
    pub title: String,
    #[serde(default)]
    pub symbol: Option<String>,
    #[serde(default)]
    pub figi: Option<String>,
    #[serde(default)]
    pub figi_origin: Option<String>,
    #[serde(default)]
    pub exchange: Option<String>,
    #[serde(default)]
    pub asset_class: Option<String>,
    #[serde(default)]
    pub modifier: Option<String>,
    pub group: String,
    #[serde(default)]
    pub function_tab: Option<String>,
}

/// One detached Launchpad peer window.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct DetachedWindowDto {
    pub id: String,
    pub panel: DetachedPanelDto,
    pub rect: WindowRectDto,
}

/// Cross-window link-group propagation event owned by Rust (Rule S4).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct LinkGroupEventDto {
    pub source_window: String,
    pub group: String,
    pub symbol: String,
    #[serde(default)]
    pub figi: Option<String>,
    #[serde(default)]
    pub exchange: Option<String>,
    #[serde(default)]
    pub asset_class: Option<String>,
    #[serde(default)]
    pub figi_origin: Option<String>,
}

/// Cross-window appearance event owned by Rust (Rule S4): the sender's window label, the new prefs (the host
/// already holds them in `user.state`) and whether a font file changed (receivers reload their font faces).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct AppearanceEventDto {
    pub source_window: String,
    pub prefs_json: String,
    #[serde(default)]
    pub fonts_changed: bool,
}

/// Validates an appearance event: a short window label and bounded JSON.
///
/// # Errors
///
/// [`IpcError::InvalidArgument`] when a field is out of bounds.
pub fn validate_appearance_event(event: &AppearanceEventDto) -> Result<(), IpcError> {
    if event.source_window.is_empty() || event.source_window.len() > 64 {
        return Err(IpcError::invalid_argument(
            "sourceWindow",
            "must be 1-64 bytes",
        ));
    }
    if event.prefs_json.is_empty() || event.prefs_json.len() > MAX_APPEARANCE_JSON {
        return Err(IpcError::invalid_argument(
            "prefsJson",
            "must be 1-262144 bytes",
        ));
    }
    Ok(())
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct PersistedDetachedStateV1 {
    schema: String,
    version: u32,
    windows: Vec<DetachedWindowDto>,
}

#[derive(Default)]
struct DetachedInner {
    windows: Vec<DetachedWindowDto>,
    pending_redocks: Vec<DetachedPanelDto>,
    next_seq: u32,
    restored: bool,
}

/// Rust-owned registry of detached Launchpad windows in [`AppState`].
pub struct DetachedWindowsState {
    inner: Mutex<DetachedInner>,
    quitting: AtomicBool,
    persist_gen: AtomicU64,
    snap_gen: AtomicU64,
}

impl Default for DetachedWindowsState {
    fn default() -> Self {
        Self {
            inner: Mutex::new(DetachedInner::default()),
            quitting: AtomicBool::new(false),
            persist_gen: AtomicU64::new(0),
            snap_gen: AtomicU64::new(0),
        }
    }
}

impl DetachedWindowsState {
    fn lock_inner(&self) -> std::sync::MutexGuard<'_, DetachedInner> {
        self.inner
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// Marks the app as quitting so window destroy events keep persisted detached windows intact.
    pub fn mark_quitting(&self) {
        self.quitting.store(true, Ordering::SeqCst);
    }

    /// Whether an explicit quit or app exit is in progress.
    #[must_use]
    pub fn is_quitting(&self) -> bool {
        self.quitting.load(Ordering::SeqCst)
    }

    /// Allocates and registers a new detached window (capped at [`MAX_DETACHED_WINDOWS`]).
    ///
    /// # Errors
    ///
    /// [`IpcError::InvalidArgument`] when the cap is reached or panel validation fails.
    pub fn register_new(
        &self,
        panel: DetachedPanelDto,
        preferred: Option<WindowRectDto>,
        monitors: &[MonitorWorkArea],
    ) -> Result<DetachedWindowDto, IpcError> {
        let panel = validate_panel_dto(&panel)?;
        let mut inner = self.lock_inner();
        if inner.windows.len() >= MAX_DETACHED_WINDOWS {
            return Err(IpcError::invalid_argument(
                "detachedWindows",
                "maximum 12 detached windows reached",
            ));
        }
        let existing: Vec<WindowRectDto> = inner.windows.iter().map(|w| w.rect).collect();
        let rect = place_detached_rect(preferred, &existing, monitors);
        let id = allocate_label(&mut inner);
        let entry = DetachedWindowDto { id, panel, rect };
        inner.windows.push(entry.clone());
        Ok(entry)
    }

    /// Registers a restored window with its saved label (or a fresh one on collision).
    pub fn register_restored(&self, mut entry: DetachedWindowDto) -> Option<DetachedWindowDto> {
        let mut inner = self.lock_inner();
        if inner.windows.len() >= MAX_DETACHED_WINDOWS {
            return None;
        }
        if !is_detached_label(&entry.id) || inner.windows.iter().any(|w| w.id == entry.id) {
            entry.id = allocate_label(&mut inner);
        } else if let Some(n) = parse_seq(&entry.id) {
            inner.next_seq = inner.next_seq.max(n);
        }
        inner.windows.push(entry.clone());
        Some(entry)
    }

    /// Marks startup restore as executed; returns `false` if it already ran.
    pub fn claim_restore(&self) -> bool {
        let mut inner = self.lock_inner();
        if inner.restored {
            return false;
        }
        inner.restored = true;
        true
    }

    /// Looks up one detached window by its label.
    #[must_use]
    pub fn get(&self, id: &str) -> Option<DetachedWindowDto> {
        self.lock_inner()
            .windows
            .iter()
            .find(|w| w.id == id)
            .cloned()
    }

    /// Snapshot of all tracked detached windows.
    #[must_use]
    pub fn list(&self) -> Vec<DetachedWindowDto> {
        self.lock_inner().windows.clone()
    }

    /// Updates a detached window's panel payload. Returns `false` if unknown.
    ///
    /// # Errors
    ///
    /// [`IpcError::InvalidArgument`] if the panel payload is invalid.
    pub fn update_panel(&self, id: &str, panel: DetachedPanelDto) -> Result<bool, IpcError> {
        let panel = validate_panel_dto(&panel)?;
        let mut inner = self.lock_inner();
        let Some(entry) = inner.windows.iter_mut().find(|w| w.id == id) else {
            return Ok(false);
        };
        entry.panel = panel;
        Ok(true)
    }

    /// Updates a detached window's tracked logical rect. Returns `true` if changed.
    pub fn update_rect(&self, id: &str, rect: WindowRectDto) -> bool {
        let mut inner = self.lock_inner();
        let Some(entry) = inner.windows.iter_mut().find(|w| w.id == id) else {
            return false;
        };
        let cleaned = WindowRectDto {
            x: rect.x.clamp(-MAX_COORD, MAX_COORD),
            y: rect.y.clamp(-MAX_COORD, MAX_COORD),
            w: rect.w.clamp(MIN_DETACHED_WIDTH, MAX_DIM),
            h: rect.h.clamp(MIN_DETACHED_HEIGHT, MAX_DIM),
        };
        if entry.rect == cleaned {
            return false;
        }
        entry.rect = cleaned;
        true
    }

    /// Removes a detached window by label and returns it if present.
    pub fn remove(&self, id: &str) -> Option<DetachedWindowDto> {
        let mut inner = self.lock_inner();
        let pos = inner.windows.iter().position(|w| w.id == id)?;
        Some(inner.windows.remove(pos))
    }

    /// Queues a re-docked panel when the main window is still booting.
    pub fn push_pending_redock(&self, panel: DetachedPanelDto) {
        self.lock_inner().pending_redocks.push(panel);
    }

    /// Drains all queued re-docked panels for the main window.
    pub fn take_pending_redocks(&self) -> Vec<DetachedPanelDto> {
        std::mem::take(&mut self.lock_inner().pending_redocks)
    }

    /// Rects of all tracked detached windows except `exclude_id`.
    #[must_use]
    pub fn peer_rects(&self, exclude_id: &str) -> Vec<WindowRectDto> {
        self.lock_inner()
            .windows
            .iter()
            .filter(|w| w.id != exclude_id)
            .map(|w| w.rect)
            .collect()
    }

    fn bump_persist_gen(&self) -> u64 {
        self.persist_gen.fetch_add(1, Ordering::SeqCst) + 1
    }

    fn current_persist_gen(&self) -> u64 {
        self.persist_gen.load(Ordering::SeqCst)
    }
}

fn allocate_label(inner: &mut DetachedInner) -> String {
    loop {
        inner.next_seq = inner.next_seq.saturating_add(1);
        let candidate = format!("{DETACHED_LABEL_PREFIX}{}", inner.next_seq);
        if !inner.windows.iter().any(|w| w.id == candidate) {
            return candidate;
        }
    }
}

fn parse_seq(label: &str) -> Option<u32> {
    label
        .strip_prefix(DETACHED_LABEL_PREFIX)?
        .parse::<u32>()
        .ok()
}

/// True when `label` is a valid detached Launchpad window label (`lp-[a-z0-9-]+`).
#[must_use]
pub fn is_detached_label(label: &str) -> bool {
    let Some(rest) = label.strip_prefix(DETACHED_LABEL_PREFIX) else {
        return false;
    };
    !rest.is_empty()
        && rest.len() <= 32
        && rest
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
}

/// Peer windows that keep the Sentinel process alive on their own (`main` and `lp-*`).
#[must_use]
pub fn is_peer_window(label: &str) -> bool {
    label == MAIN_WINDOW_LABEL || is_detached_label(label)
}

/// Decides whether closing `closed_label` should exit the application.
/// Closing `main` keeps the app running while any detached window remains open;
/// closing the last peer window exits the app.
#[must_use]
pub fn should_exit_after_close(closed_label: &str, open_labels: &[String], quitting: bool) -> bool {
    if quitting {
        return true;
    }
    if !is_peer_window(closed_label) {
        return false;
    }
    !open_labels
        .iter()
        .any(|label| label != closed_label && is_peer_window(label))
}

/// Native window title for a detached panel (taskbar / Alt+Tab).
#[must_use]
pub fn window_title_for_panel(panel: &DetachedPanelDto) -> String {
    let label = match panel.symbol.as_deref().filter(|s| !s.is_empty()) {
        Some(sym) => format!("{sym} {}", panel.invoked_code),
        None => {
            if panel.title.trim().is_empty() {
                panel.invoked_code.clone()
            } else {
                format!("{} {}", panel.invoked_code, panel.title.trim())
            }
        }
    };
    format!("Sentinel — {label}")
}

fn check_short_str(field: &str, value: &str, max_len: usize) -> Result<String, IpcError> {
    let trimmed = value.trim();
    if trimmed.is_empty() || trimmed.len() > max_len || trimmed.chars().any(char::is_control) {
        return Err(IpcError::invalid_argument(
            field,
            "non-empty printable text",
        ));
    }
    Ok(trimmed.to_owned())
}

fn check_opt_str(
    field: &str,
    value: &Option<String>,
    max_len: usize,
) -> Result<Option<String>, IpcError> {
    match value {
        None => Ok(None),
        Some(raw) => {
            let trimmed = raw.trim();
            if trimmed.is_empty() {
                return Ok(None);
            }
            if trimmed.len() > max_len || trimmed.chars().any(char::is_control) {
                return Err(IpcError::invalid_argument(field, "printable text"));
            }
            Ok(Some(trimmed.to_owned()))
        }
    }
}

/// Validates and normalizes a `DetachedPanelDto` at the IPC boundary.
///
/// # Errors
///
/// [`IpcError::InvalidArgument`] on malformed fields.
pub fn validate_panel_dto(panel: &DetachedPanelDto) -> Result<DetachedPanelDto, IpcError> {
    let command_code = check_short_str("commandCode", &panel.command_code, 32)?;
    let invoked_code = check_short_str("invokedCode", &panel.invoked_code, 32)?;
    let title = check_short_str("title", &panel.title, 128)?;
    if !VALID_GROUPS.contains(&panel.group.as_str()) {
        return Err(IpcError::invalid_argument(
            "group",
            "must be A, B, C, D or None",
        ));
    }
    let figi_origin = check_opt_str("figiOrigin", &panel.figi_origin, 16)?;
    if let Some(ref origin) = figi_origin {
        if origin != "mock" && origin != "verified" {
            return Err(IpcError::invalid_argument(
                "figiOrigin",
                "must be mock or verified",
            ));
        }
    }
    Ok(DetachedPanelDto {
        command_code,
        invoked_code,
        title,
        symbol: check_opt_str("symbol", &panel.symbol, 64)?,
        figi: check_opt_str("figi", &panel.figi, 32)?,
        figi_origin,
        exchange: check_opt_str("exchange", &panel.exchange, 32)?,
        asset_class: check_opt_str("assetClass", &panel.asset_class, 32)?,
        modifier: check_opt_str("modifier", &panel.modifier, 64)?,
        group: panel.group.clone(),
        function_tab: check_opt_str("functionTab", &panel.function_tab, 64)?,
    })
}

/// Validates a cross-window link-group event.
///
/// # Errors
///
/// [`IpcError::InvalidArgument`] if the group or symbol is invalid.
pub fn validate_link_group_event(event: &LinkGroupEventDto) -> Result<LinkGroupEventDto, IpcError> {
    let source_window = check_short_str("sourceWindow", &event.source_window, 48)?;
    if !matches!(event.group.as_str(), "A" | "B" | "C" | "D") {
        return Err(IpcError::invalid_argument("group", "must be A, B, C or D"));
    }
    let symbol = check_short_str("symbol", &event.symbol, 64)?;
    let figi_origin = check_opt_str("figiOrigin", &event.figi_origin, 16)?;
    if let Some(ref origin) = figi_origin {
        if origin != "mock" && origin != "verified" {
            return Err(IpcError::invalid_argument(
                "figiOrigin",
                "must be mock or verified",
            ));
        }
    }
    Ok(LinkGroupEventDto {
        source_window,
        group: event.group.clone(),
        symbol,
        figi: check_opt_str("figi", &event.figi, 32)?,
        exchange: check_opt_str("exchange", &event.exchange, 32)?,
        asset_class: check_opt_str("assetClass", &event.asset_class, 32)?,
        figi_origin,
    })
}

// -----------------------------------------------------------------------------
// Multi-monitor geometry & magnetic snapping (PersonalBB P-55 semantics)
// -----------------------------------------------------------------------------

fn i64_overlap(a0: i64, a1: i64, b0: i64, b1: i64) -> i64 {
    (a1.min(b1) - a0.max(b0)).max(0)
}

fn rect_area_overlap(r: WindowRectDto, m: MonitorWorkArea) -> i64 {
    let rx = i64::from(r.x);
    let ry = i64::from(r.y);
    let rw = i64::from(r.w);
    let rh = i64::from(r.h);
    let mx = i64::from(m.x);
    let my = i64::from(m.y);
    let mw = i64::from(m.w);
    let mh = i64::from(m.h);
    i64_overlap(rx, rx + rw, mx, mx + mw) * i64_overlap(ry, ry + rh, my, my + mh)
}

/// Clamps `rect` into `area`, shrinking if the window is larger than the monitor work area.
#[must_use]
pub fn fit_in_monitor(rect: WindowRectDto, area: MonitorWorkArea) -> WindowRectDto {
    let max_w = area.w.max(MIN_DETACHED_WIDTH);
    let max_h = area.h.max(MIN_DETACHED_HEIGHT);
    let w = rect.w.clamp(MIN_DETACHED_WIDTH, max_w).min(area.w.max(1));
    let h = rect.h.clamp(MIN_DETACHED_HEIGHT, max_h).min(area.h.max(1));
    let min_x = i64::from(area.x);
    let max_x = (i64::from(area.x) + i64::from(area.w) - i64::from(w)).max(min_x);
    let min_y = i64::from(area.y);
    let max_y = (i64::from(area.y) + i64::from(area.h) - i64::from(h)).max(min_y);
    let x = i64::from(rect.x).clamp(min_x, max_x);
    let y = i64::from(rect.y).clamp(min_y, max_y);
    WindowRectDto {
        x: i32::try_from(x).unwrap_or(area.x),
        y: i32::try_from(y).unwrap_or(area.y),
        w,
        h,
    }
}

/// True when `rect` has enough visible area and a grabbable titlebar on at least one monitor.
#[must_use]
pub fn is_rect_on_monitors(rect: WindowRectDto, monitors: &[MonitorWorkArea]) -> bool {
    let rx = i64::from(rect.x);
    let ry = i64::from(rect.y);
    let rw = i64::from(rect.w);
    let rh = i64::from(rect.h);
    monitors.iter().any(|m| {
        let mx = i64::from(m.x);
        let my = i64::from(m.y);
        let mw = i64::from(m.w);
        let mh = i64::from(m.h);
        let ox = i64_overlap(rx, rx + rw, mx, mx + mw);
        let oy = i64_overlap(ry, ry + rh, my, my + mh);
        let title_visible = ry >= my - 8 && ry <= my + mh - 36;
        ox >= i64::from(MIN_VISIBLE_W) && oy >= i64::from(MIN_VISIBLE_H) && title_visible
    })
}

fn nearest_monitor(rect: WindowRectDto, monitors: &[MonitorWorkArea]) -> Option<MonitorWorkArea> {
    let cx = i64::from(rect.x) + i64::from(rect.w) / 2;
    let cy = i64::from(rect.y) + i64::from(rect.h) / 2;
    monitors.iter().copied().min_by_key(|m| {
        let mx = i64::from(m.x) + i64::from(m.w) / 2;
        let my = i64::from(m.y) + i64::from(m.h) / 2;
        let dx = cx - mx;
        let dy = cy - my;
        dx.saturating_mul(dx).saturating_add(dy.saturating_mul(dy))
    })
}

/// Repairs a window rect against live monitors: preserves valid multi-monitor rects (including
/// negative coordinates), and pulls off-screen or undersized rects back onto the nearest monitor.
#[must_use]
pub fn sanitize_window_rect(rect: WindowRectDto, monitors: &[MonitorWorkArea]) -> WindowRectDto {
    let sized = WindowRectDto {
        x: rect.x.clamp(-MAX_COORD, MAX_COORD),
        y: rect.y.clamp(-MAX_COORD, MAX_COORD),
        w: rect.w.clamp(MIN_DETACHED_WIDTH, MAX_DIM),
        h: rect.h.clamp(MIN_DETACHED_HEIGHT, MAX_DIM),
    };
    if monitors.is_empty() {
        return sized;
    }
    if is_rect_on_monitors(sized, monitors) {
        return sized;
    }
    let target = nearest_monitor(sized, monitors).unwrap_or(monitors[0]);
    fit_in_monitor(sized, target)
}

/// Chooses placement for a newly detached window: honors `preferred` (repaired to live monitors),
/// or cascades cleanly away from `existing` on the primary monitor.
#[must_use]
pub fn place_detached_rect(
    preferred: Option<WindowRectDto>,
    existing: &[WindowRectDto],
    monitors: &[MonitorWorkArea],
) -> WindowRectDto {
    if let Some(pref) = preferred {
        return sanitize_window_rect(pref, monitors);
    }
    let primary = monitors.first().copied().unwrap_or(MonitorWorkArea {
        x: 0,
        y: 0,
        w: 1920,
        h: 1032,
    });
    let w = DEFAULT_DETACHED_WIDTH.min(primary.w.max(MIN_DETACHED_WIDTH));
    let h = DEFAULT_DETACHED_HEIGHT.min(primary.h.max(MIN_DETACHED_HEIGHT));
    if let Some(last) = existing.last() {
        let next = WindowRectDto {
            x: last.x.saturating_add(DETACHED_CASCADE_STEP),
            y: last.y.saturating_add(DETACHED_CASCADE_STEP),
            w,
            h,
        };
        let fits_x =
            i64::from(next.x) + i64::from(w) <= i64::from(primary.x) + i64::from(primary.w);
        let fits_y =
            i64::from(next.y) + i64::from(h) <= i64::from(primary.y) + i64::from(primary.h);
        if fits_x && fits_y && is_rect_on_monitors(next, &[primary]) {
            return next;
        }
    }
    let start = WindowRectDto {
        x: primary.x.saturating_add(48),
        y: primary.y.saturating_add(48),
        w,
        h,
    };
    fit_in_monitor(start, primary)
}

fn axis_separation(a0: i64, a1: i64, b0: i64, b1: i64) -> i64 {
    (b0 - a1).max(a0 - b1).max(0)
}

/// Magnetic edge snapping for a moved detached window against its monitor work area and peers
/// (PersonalBB P-55 `lp-dock-core.ts` semantics).
#[must_use]
pub fn snap_window_rect(
    rect: WindowRectDto,
    peers: &[WindowRectDto],
    monitors: &[MonitorWorkArea],
    reach: i32,
) -> WindowRectDto {
    let Some(area) = monitors
        .iter()
        .copied()
        .max_by_key(|m| rect_area_overlap(rect, *m))
        .filter(|m| rect_area_overlap(rect, *m) > 0)
    else {
        return rect;
    };
    let reach64 = i64::from(reach.max(0));
    let snap_axis = |start: i64,
                     size: i64,
                     cross_start: i64,
                     cross_size: i64,
                     lower: i64,
                     upper: i64,
                     peer_vals: &[(i64, i64, i64, i64)]|
     -> i64 {
        let end = start + size;
        let min_start = lower.min(start);
        let max_end = upper.max(end);
        let mut leading = vec![lower];
        let mut trailing = vec![upper];
        for &(p_at, p_size, p_cross, p_cross_size) in peer_vals {
            let apart = axis_separation(
                cross_start,
                cross_start + cross_size,
                p_cross,
                p_cross + p_cross_size,
            );
            if apart <= reach64 {
                leading.push(p_at + p_size);
                trailing.push(p_at);
            }
            if apart <= 4 * reach64 {
                leading.push(p_at);
                trailing.push(p_at + p_size);
            }
        }
        let mut best_dist = i64::MAX;
        let mut result = start;
        for target in leading {
            let delta = target - start;
            let dist = delta.abs();
            if dist <= reach64 && dist < best_dist {
                let a = start + delta;
                let z = end + delta;
                if a >= min_start && z <= max_end {
                    best_dist = dist;
                    result = a;
                }
            }
        }
        for target in trailing {
            let delta = target - end;
            let dist = delta.abs();
            if dist <= reach64 && dist < best_dist {
                let a = start + delta;
                let z = end + delta;
                if a >= min_start && z <= max_end {
                    best_dist = dist;
                    result = a;
                }
            }
        }
        result
    };

    let x_peers: Vec<(i64, i64, i64, i64)> = peers
        .iter()
        .map(|p| {
            (
                i64::from(p.x),
                i64::from(p.w),
                i64::from(p.y),
                i64::from(p.h),
            )
        })
        .collect();
    let y_peers: Vec<(i64, i64, i64, i64)> = peers
        .iter()
        .map(|p| {
            (
                i64::from(p.y),
                i64::from(p.h),
                i64::from(p.x),
                i64::from(p.w),
            )
        })
        .collect();

    let x = snap_axis(
        i64::from(rect.x),
        i64::from(rect.w),
        i64::from(rect.y),
        i64::from(rect.h),
        i64::from(area.x),
        i64::from(area.x) + i64::from(area.w),
        &x_peers,
    );
    let y = snap_axis(
        i64::from(rect.y),
        i64::from(rect.h),
        i64::from(rect.x),
        i64::from(rect.w),
        i64::from(area.y),
        i64::from(area.y) + i64::from(area.h),
        &y_peers,
    );
    WindowRectDto {
        x: i32::try_from(x).unwrap_or(rect.x),
        y: i32::try_from(y).unwrap_or(rect.y),
        w: rect.w,
        h: rect.h,
    }
}

// -----------------------------------------------------------------------------
// Persistence serialization & validation
// -----------------------------------------------------------------------------

/// Serializes the current detached windows list to versioned JSON.
///
/// # Errors
///
/// [`IpcError::Internal`] if JSON serialization fails.
pub fn serialize_persisted_state(windows: &[DetachedWindowDto]) -> Result<String, IpcError> {
    let payload = PersistedDetachedStateV1 {
        schema: DETACHED_SCHEMA.to_owned(),
        version: DETACHED_SCHEMA_VERSION,
        windows: windows.iter().take(MAX_DETACHED_WINDOWS).cloned().collect(),
    };
    serde_json::to_string(&payload).map_err(|_| IpcError::internal("detached_serialize"))
}

/// Parses persisted JSON, drops invalid entries, repairs off-screen rects against `monitors`,
/// and returns `(windows, repaired_any)`.
#[must_use]
pub fn parse_persisted_state(
    raw: &str,
    monitors: &[MonitorWorkArea],
) -> (Vec<DetachedWindowDto>, bool) {
    let Ok(parsed) = serde_json::from_str::<PersistedDetachedStateV1>(raw) else {
        return (Vec::new(), false);
    };
    if parsed.schema != DETACHED_SCHEMA || parsed.version != DETACHED_SCHEMA_VERSION {
        return (Vec::new(), false);
    }
    let mut out = Vec::new();
    let mut repaired = false;
    for entry in parsed.windows.into_iter().take(MAX_DETACHED_WINDOWS) {
        let Ok(panel) = validate_panel_dto(&entry.panel) else {
            repaired = true;
            continue;
        };
        let rect = sanitize_window_rect(entry.rect, monitors);
        if rect != entry.rect {
            repaired = true;
        }
        out.push(DetachedWindowDto {
            id: entry.id,
            panel,
            rect,
        });
    }
    (out, repaired)
}

/// Persists `windows` into `StateStore`.
///
/// # Errors
///
/// [`IpcError::Internal`] or [`IpcError::Storage`].
pub async fn persist_snapshot(
    handles: &StorageHandles,
    windows: &[DetachedWindowDto],
) -> Result<(), IpcError> {
    let json = serialize_persisted_state(windows)?;
    handles
        .state
        .put_workspace_layout(DETACHED_LAYOUT_KEY, LayoutProfile::Widescreen, &json)
        .await?;
    Ok(())
}

/// Persists the current detached windows state if storage is ready (best-effort).
pub async fn persist_current<R: Runtime>(app: &AppHandle<R>) {
    let Some(state) = app.try_state::<AppState>() else {
        return;
    };
    let Ok(handles) = state.storage() else {
        return;
    };
    let snapshot = state.windows.list();
    if let Err(error) = persist_snapshot(handles, &snapshot).await {
        tracing::warn!(target: "sentinel::desktop", %error, "failed to persist detached windows");
    }
}

/// Schedules a debounced persist after move/resize events.
pub fn schedule_persist<R: Runtime>(app: &AppHandle<R>) {
    let Some(state) = app.try_state::<AppState>() else {
        return;
    };
    let target_gen = state.windows.bump_persist_gen();
    let handle = app.clone();
    tauri::async_runtime::spawn(async move {
        tokio::time::sleep(Duration::from_millis(PERSIST_DEBOUNCE_MS)).await;
        let Some(state) = handle.try_state::<AppState>() else {
            return;
        };
        if state.windows.current_persist_gen() != target_gen {
            return;
        }
        persist_current(&handle).await;
    });
}

// -----------------------------------------------------------------------------
// Tauri window orchestration
// -----------------------------------------------------------------------------

/// Reads logical work areas of all connected monitors (returns empty on `MockRuntime`,
/// whose `available_monitors` is `todo!()` in Tauri 2).
#[must_use]
pub fn collect_monitors<R: Runtime>(app: &AppHandle<R>) -> Vec<MonitorWorkArea> {
    if std::any::TypeId::of::<R>() != std::any::TypeId::of::<tauri::Wry>() {
        return Vec::new();
    }
    let Ok(monitors) = app.available_monitors() else {
        return Vec::new();
    };
    monitors
        .into_iter()
        .map(|m| {
            let scale = m.scale_factor();
            let k = if scale.is_finite() && scale > 0.0 {
                scale
            } else {
                1.0
            };
            let work = m.work_area();
            #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
            let x = (f64::from(work.position.x) / k).round() as i32;
            #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
            let y = (f64::from(work.position.y) / k).round() as i32;
            #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
            let w = (f64::from(work.size.width) / k).round().max(1.0) as u32;
            #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
            let h = (f64::from(work.size.height) / k).round().max(1.0) as u32;
            MonitorWorkArea { x, y, w, h }
        })
        .collect()
}

/// Spawns a frameless detached Launchpad OS window for `entry`.
///
/// # Errors
///
/// [`IpcError::Internal`] if window creation fails.
pub fn spawn_detached_window<R: Runtime>(
    app: &AppHandle<R>,
    entry: &DetachedWindowDto,
) -> Result<(), IpcError> {
    if let Some(existing) = app.get_webview_window(&entry.id) {
        let _ = existing.unminimize();
        let _ = existing.show();
        let _ = existing.set_focus();
        return Ok(());
    }
    let url = WebviewUrl::App(format!("index.html?detached={}", entry.id).into());
    let title = window_title_for_panel(&entry.panel);
    WebviewWindowBuilder::new(app, &entry.id, url)
        .title(&title)
        .position(f64::from(entry.rect.x), f64::from(entry.rect.y))
        .inner_size(f64::from(entry.rect.w), f64::from(entry.rect.h))
        .min_inner_size(f64::from(MIN_DETACHED_WIDTH), f64::from(MIN_DETACHED_HEIGHT))
        .resizable(true)
        .decorations(false)
        .shadow(true)
        .background_color(Color(0, 0, 0, 255))
        .build()
        .map_err(|error| {
            tracing::warn!(target: "sentinel::desktop", %error, label = %entry.id, "failed to create detached window");
            IpcError::internal("detached_window_create")
        })?;
    Ok(())
}

/// Brings the main window to the front, recreating it if it was previously closed.
/// Returns `Ok(true)` if a new main window was created, `Ok(false)` if it was already open.
///
/// # Errors
///
/// [`IpcError::Internal`] if creating the main window fails.
pub fn ensure_main_window<R: Runtime>(app: &AppHandle<R>) -> Result<bool, IpcError> {
    if let Some(main) = app.get_webview_window(MAIN_WINDOW_LABEL) {
        let _ = main.unminimize();
        let _ = main.show();
        let _ = main.set_focus();
        return Ok(false);
    }
    WebviewWindowBuilder::new(app, MAIN_WINDOW_LABEL, WebviewUrl::App("index.html".into()))
        .title("Sentinel")
        .inner_size(1600.0, 900.0)
        .min_inner_size(1024.0, 640.0)
        .resizable(true)
        .decorations(false)
        .shadow(true)
        .center()
        .background_color(Color(0, 0, 0, 255))
        .build()
        .map_err(|error| {
            tracing::warn!(target: "sentinel::desktop", %error, "failed to reopen main window");
            IpcError::internal("main_window_create")
        })?;
    Ok(true)
}

/// Notifies all windows that the set of detached windows changed.
pub fn emit_detached_changed<R: Runtime>(app: &AppHandle<R>) {
    if let Some(state) = app.try_state::<AppState>() {
        let count = u32::try_from(state.windows.list().len()).unwrap_or(u32::MAX);
        let _ = app.emit(EVENT_DETACHED_CHANGED, count);
    }
}

/// Restores persisted detached windows once storage is ready on startup.
pub async fn restore_detached_windows<R: Runtime>(
    app: &AppHandle<R>,
    state_store: &StateStore,
) -> usize {
    if std::env::var_os("SENTINEL_NO_RESTORE_WINDOWS").is_some_and(|v| v == "1") {
        return 0;
    }
    let Some(state) = app.try_state::<AppState>() else {
        return 0;
    };
    if !state.windows.claim_restore() {
        return 0;
    }
    let raw = match state_store
        .workspace_layout(DETACHED_LAYOUT_KEY, LayoutProfile::Widescreen)
        .await
    {
        Ok(Some(json)) => json,
        Ok(None) => return 0,
        Err(error) => {
            tracing::warn!(target: "sentinel::desktop", %error, "failed to load detached windows");
            return 0;
        }
    };
    let monitors = collect_monitors(app);
    let (entries, repaired) = parse_persisted_state(&raw, &monitors);
    let mut restored = 0usize;
    for entry in entries {
        let Some(registered) = state.windows.register_restored(entry) else {
            continue;
        };
        if spawn_detached_window(app, &registered).is_ok() {
            restored += 1;
        } else {
            let _ = state.windows.remove(&registered.id);
        }
    }
    if repaired {
        persist_current(app).await;
    }
    if restored > 0 {
        tracing::info!(target: "sentinel::desktop", count = restored, "detached windows restored");
        emit_detached_changed(app);
    }
    restored
}

/// Reads the current logical rect of `window` (returns `None` when minimized or maximized).
#[must_use]
pub fn current_logical_rect<R: Runtime>(window: &tauri::Window<R>) -> Option<WindowRectDto> {
    if window.is_minimized().unwrap_or(false) || window.is_maximized().unwrap_or(false) {
        return None;
    }
    let pos = window.outer_position().ok()?;
    let size = window.inner_size().ok()?;
    let scale = window
        .scale_factor()
        .ok()
        .filter(|s| s.is_finite() && *s > 0.0)?;
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    let rect = WindowRectDto {
        x: (f64::from(pos.x) / scale).round() as i32,
        y: (f64::from(pos.y) / scale).round() as i32,
        w: (f64::from(size.width) / scale).round().max(1.0) as u32,
        h: (f64::from(size.height) / scale).round().max(1.0) as u32,
    };
    Some(rect)
}

/// Snaps detached window `id` to its monitor work-area edges and peer detached windows
/// (P-55 magnetic docking). Returns the window's rect after snapping.
pub fn snap_now<R: Runtime>(app: &AppHandle<R>, id: &str) -> Option<WindowRectDto> {
    let state = app.try_state::<AppState>()?;
    let win = app.get_webview_window(id)?;
    let cur = current_logical_rect(&win.as_ref().window())?;
    let monitors = collect_monitors(app);
    let peers = state.windows.peer_rects(id);
    let snapped = snap_window_rect(cur, &peers, &monitors, DETACHED_SNAP_REACH);
    if snapped != cur {
        let _ = win.set_position(tauri::LogicalPosition::new(
            f64::from(snapped.x),
            f64::from(snapped.y),
        ));
        if state.windows.update_rect(id, snapped) {
            schedule_persist(app);
        }
    }
    Some(snapped)
}

/// Snaps a detached window once it has stopped moving for [`SNAP_SETTLE_MS`].
pub fn schedule_snap<R: Runtime>(app: &AppHandle<R>, id: &str) {
    let Some(state) = app.try_state::<AppState>() else {
        return;
    };
    let target_gen = state.windows.snap_gen.fetch_add(1, Ordering::SeqCst) + 1;
    let handle = app.clone();
    let id = id.to_owned();
    tauri::async_runtime::spawn(async move {
        tokio::time::sleep(Duration::from_millis(SNAP_SETTLE_MS)).await;
        let Some(state) = handle.try_state::<AppState>() else {
            return;
        };
        if state.windows.snap_gen.load(Ordering::SeqCst) != target_gen {
            return;
        }
        let _ = snap_now(&handle, &id);
    });
}

/// Handles `WindowEvent`s for multi-window lifecycle, geometry tracking and DataHub cleanup.
pub fn handle_window_event<R: Runtime>(window: &tauri::Window<R>, event: &tauri::WindowEvent) {
    let label = window.label();
    let app = window.app_handle();
    match event {
        tauri::WindowEvent::Moved(_) | tauri::WindowEvent::Resized(_) => {
            if !is_detached_label(label) {
                return;
            }
            if let Some(rect) = current_logical_rect(window) {
                if let Some(state) = app.try_state::<AppState>() {
                    if state.windows.update_rect(label, rect) {
                        schedule_persist(app);
                        if matches!(event, tauri::WindowEvent::Moved(_)) {
                            schedule_snap(app, label);
                        }
                    }
                }
            }
        }
        tauri::WindowEvent::Destroyed => {
            let quitting = if let Some(state) = app.try_state::<AppState>() {
                let _ = state.broker.unsubscribe_owner(label);
                let is_quitting = state.windows.is_quitting();
                if is_detached_label(label) && !is_quitting && state.windows.remove(label).is_some()
                {
                    let handle = app.clone();
                    tauri::async_runtime::spawn(async move {
                        persist_current(&handle).await;
                    });
                    emit_detached_changed(app);
                }
                is_quitting
            } else {
                false
            };
            let open: Vec<String> = app.webview_windows().into_keys().collect();
            if should_exit_after_close(label, &open, quitting) {
                if let Some(state) = app.try_state::<AppState>() {
                    state.windows.mark_quitting();
                }
                app.exit(0);
            }
        }
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]
    use super::*;

    fn primary() -> MonitorWorkArea {
        MonitorWorkArea {
            x: 0,
            y: 0,
            w: 1920,
            h: 1032,
        }
    }

    fn left_monitor() -> MonitorWorkArea {
        MonitorWorkArea {
            x: -1920,
            y: 0,
            w: 1920,
            h: 1080,
        }
    }

    fn sample_panel(code: &str, sym: Option<&str>) -> DetachedPanelDto {
        DetachedPanelDto {
            command_code: code.to_owned(),
            invoked_code: code.to_owned(),
            title: format!("Title {code}"),
            symbol: sym.map(str::to_owned),
            figi: None,
            figi_origin: None,
            exchange: Some("US".to_owned()),
            asset_class: Some("EQ".to_owned()),
            modifier: None,
            group: "A".to_owned(),
            function_tab: None,
        }
    }

    #[test]
    fn peer_lifecycle_closing_main_keeps_detached_windows_alive() {
        let l = |v: &[&str]| v.iter().map(|s| (*s).to_owned()).collect::<Vec<_>>();
        // Closing main with no detached windows exits the app.
        assert!(should_exit_after_close("main", &l(&["main"]), false));
        assert!(should_exit_after_close("main", &l(&[]), false));
        // Closing main while a detached window is open keeps the app alive.
        assert!(!should_exit_after_close(
            "main",
            &l(&["main", "lp-1"]),
            false
        ));
        assert!(!should_exit_after_close(
            "main",
            &l(&["lp-1", "lp-2"]),
            false
        ));
        // Closing one detached window while another peer stays open keeps the app alive.
        assert!(!should_exit_after_close(
            "lp-1",
            &l(&["lp-1", "lp-2"]),
            false
        ));
        assert!(!should_exit_after_close(
            "lp-1",
            &l(&["main", "lp-1"]),
            false
        ));
        // Closing the last remaining detached window exits the app.
        assert!(should_exit_after_close("lp-2", &l(&["lp-2"]), false));
        assert!(should_exit_after_close("lp-2", &l(&[]), false));
        // Explicit quit always exits.
        assert!(should_exit_after_close("main", &l(&["main", "lp-1"]), true));
    }

    #[test]
    fn label_validation_accepts_only_lp_slugs() {
        assert!(is_detached_label("lp-1"));
        assert!(is_detached_label("lp-abc-123"));
        assert!(!is_detached_label("lp-"));
        assert!(!is_detached_label("main"));
        assert!(!is_detached_label("lp-UPPER"));
        assert!(!is_detached_label("panel-1"));
    }

    #[test]
    fn multi_monitor_rect_repair_preserves_negative_monitor_and_repairs_unplugged() {
        let dual = [primary(), left_monitor()];
        let on_left = WindowRectDto {
            x: -1400,
            y: 120,
            w: 820,
            h: 560,
        };
        assert_eq!(sanitize_window_rect(on_left, &dual), on_left);

        // Unplug the left monitor -> repaired cleanly onto primary monitor.
        let repaired = sanitize_window_rect(on_left, &[primary()]);
        assert_eq!(
            repaired,
            WindowRectDto {
                x: 0,
                y: 120,
                w: 820,
                h: 560,
            }
        );

        // Undersized & far off-screen -> clamped to minimum size and brought on-screen.
        let corrupt = WindowRectDto {
            x: 9000,
            y: -900,
            w: 10,
            h: 10,
        };
        let fixed = sanitize_window_rect(corrupt, &[primary()]);
        assert_eq!(fixed.w, MIN_DETACHED_WIDTH);
        assert_eq!(fixed.h, MIN_DETACHED_HEIGHT);
        assert!(is_rect_on_monitors(fixed, &[primary()]));
    }

    #[test]
    fn snap_window_rect_aligns_to_peer_and_monitor_edges() {
        let peer = WindowRectDto {
            x: 120,
            y: 100,
            w: 450,
            h: 350,
        };
        let moving = WindowRectDto {
            x: 576,
            y: 104,
            w: 500,
            h: 320,
        };
        let snapped = snap_window_rect(moving, &[peer], &[primary()], DETACHED_SNAP_REACH);
        assert_eq!(
            snapped,
            WindowRectDto {
                x: 570,
                y: 100,
                w: 500,
                h: 320,
            }
        );
        // Snapping to negative-coordinate monitor corner.
        let left_win = WindowRectDto {
            x: -1914,
            y: 6,
            w: 650,
            h: 400,
        };
        assert_eq!(
            snap_window_rect(left_win, &[], &[primary(), left_monitor()], 8),
            WindowRectDto {
                x: -1920,
                y: 0,
                w: 650,
                h: 400,
            }
        );
    }

    #[test]
    fn persistence_round_trip_repairs_offscreen_and_drops_corrupt_entries() {
        let state = DetachedWindowsState::default();
        let a = state
            .register_new(
                sample_panel("G", Some("AAPL")),
                Some(WindowRectDto {
                    x: -1200,
                    y: 80,
                    w: 800,
                    h: 500,
                }),
                &[primary(), left_monitor()],
            )
            .unwrap();
        let json = serialize_persisted_state(&[a]).unwrap();
        // Reload with left monitor unplugged -> repaired onto primary.
        let (loaded, repaired) = parse_persisted_state(&json, &[primary()]);
        assert!(repaired);
        assert_eq!(loaded.len(), 1);
        assert_eq!(loaded[0].rect.x, 0);
        assert_eq!(loaded[0].panel.command_code, "G");
        assert_eq!(loaded[0].panel.symbol.as_deref(), Some("AAPL"));

        // Corrupt JSON yields empty list without panicking.
        let (bad, _) = parse_persisted_state("{not json", &[primary()]);
        assert!(bad.is_empty());
    }

    #[test]
    fn cap_enforces_max_12_detached_windows() {
        let state = DetachedWindowsState::default();
        for _ in 0..MAX_DETACHED_WINDOWS {
            state
                .register_new(sample_panel("QM", None), None, &[primary()])
                .unwrap();
        }
        let err = state
            .register_new(sample_panel("QM", None), None, &[primary()])
            .unwrap_err();
        assert!(matches!(err, IpcError::InvalidArgument { .. }));
    }
}
