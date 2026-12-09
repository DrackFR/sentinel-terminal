// Detached Launchpad window helpers (SPEC-0020 A8). Placement, off-screen repair and magnetic
// snapping of the OS windows live in Rust (`src-tauri/src/windows.rs`); this file only holds the
// pure drag-out rules the main Launchpad needs. No DOM, no storage, no telemetry.

/** A native OS window's rect in logical CSS px on the virtual desktop. */
export interface WindowRect {
  x: number;
  y: number;
  w: number;
  h: number;
}

export const DETACHED_MIN_W = 360;
export const DETACHED_MIN_H = 240;
export const DRAG_OUT_MARGIN_PX = 24;

/** True when `id` is a valid detached Launchpad window label (`lp-[a-z0-9-]+`). */
export function isDetachedId(id: string | null | undefined): id is string {
  return typeof id === "string" && /^lp-[a-z0-9-]{1,32}$/.test(id);
}

/**
 * True when a panel header drag pointer has left the main window viewport by more than `margin` px,
 * signaling a drag-out detach (chosen so dock zones near edges, e.g. `py = -5` over the toolbar,
 * still dock inside the main window).
 */
export function shouldDetachOnDragOut(
  clientX: number,
  clientY: number,
  viewport: { width: number; height: number },
  margin: number = DRAG_OUT_MARGIN_PX,
): boolean {
  if (!Number.isFinite(viewport.width) || !Number.isFinite(viewport.height) || viewport.width <= 0 || viewport.height <= 0) {
    return false;
  }
  return (
    clientX < -margin ||
    clientX > viewport.width + margin ||
    clientY < -margin ||
    clientY > viewport.height + margin
  );
}

/** Computes the initial OS window rect when a panel is dropped outside the main window. */
export function dragOutRect(panelSize: { w: number; h: number }, screenX: number, screenY: number): WindowRect {
  const w = Math.max(DETACHED_MIN_W, Math.round(panelSize.w));
  const h = Math.max(DETACHED_MIN_H, Math.round(panelSize.h));
  return {
    x: Math.round(screenX - w / 2),
    y: Math.round(screenY - 16),
    w,
    h,
  };
}
