// Pointer gestures on the launchpad (SPEC-0020 §4.5): move and 8 resize handles, rAF-coalesced,
// snapping and dock zones from geometry.ts (no geometry math here). During a gesture only the active
// panel's element is written (CSSOM) and the model is not notified; end() commits one undo entry.
import { type DockZone, type Rect, type ResizeHandle, dockRect, dockZoneAt, snapMove, snapResize } from "./geometry";
import type { LayoutManager } from "./layout";

export type { ResizeHandle };
export const RESIZE_HANDLES: readonly ResizeHandle[] = ["n", "s", "e", "w", "ne", "nw", "se", "sw"];

export interface GestureView {
  elementOf(id: string): HTMLElement | undefined;
  zoom(): number;
  /** Client point → canvas px (zoom 1). Without it, dock zones are not detected. */
  canvasPoint?(clientX: number, clientY: number): { x: number; y: number };
  /** Dock-zone preview (null hides it). */
  preview?(rect: Rect | null): void;
  /** True when a header drag has left the window bounds to detach (SPEC-0020 A8). */
  shouldDetach?(clientX: number, clientY: number): boolean;
  /** Visual indicator on the panel while dragged outside the window bounds. */
  setDetaching?(panelId: string, on: boolean): void;
  /** Called on mouseup when a header drag ended outside the window bounds. */
  onDetachGesture?(panelId: string, rect: Rect, screenX: number, screenY: number): void;
}

interface Active {
  readonly id: string;
  readonly kind: "move" | ResizeHandle;
  readonly start: Rect;
  readonly x0: number;
  readonly y0: number;
  readonly others: readonly Rect[];
  x: number;
  y: number;
  screenX: number;
  screenY: number;
  rect: Rect;
  dock: DockZone | null;
  detaching: boolean;
  moved: boolean;
}

export class GestureController {
  private active: Active | undefined;
  private frame: number | undefined;

  constructor(
    private readonly layout: LayoutManager,
    private readonly view: GestureView,
    private readonly raf: (cb: FrameRequestCallback) => number = (cb) => requestAnimationFrame(cb),
  ) {}

  get isActive(): boolean {
    return this.active !== undefined;
  }

  begin(panelId: string, kind: "move" | ResizeHandle, clientX: number, clientY: number, screenX = clientX, screenY = clientY): void {
    const p = this.layout.getPanel(panelId);
    if (p === undefined || this.layout.locked || this.layout.maximizedId !== undefined) {
      return;
    }
    const others = this.layout.panels.filter((o) => o.id !== panelId).map((o) => o.rect);
    this.active = {
      id: panelId,
      kind,
      start: { ...p.rect },
      x0: clientX,
      y0: clientY,
      others,
      x: clientX,
      y: clientY,
      screenX,
      screenY,
      rect: { ...p.rect },
      dock: null,
      detaching: false,
      moved: false,
    };
    document.body.classList.add("is-gesturing");
  }

  move(clientX: number, clientY: number, screenX = clientX, screenY = clientY): void {
    const a = this.active;
    if (a === undefined) return;
    a.x = clientX;
    a.y = clientY;
    a.screenX = screenX;
    a.screenY = screenY;
    if (this.frame === undefined) {
      // A synchronous raf (tests, fallbacks) has already run the step: keep no stale frame id.
      let ran = false;
      const id = this.raf(() => {
        ran = true;
        this.frame = undefined;
        this.step();
      });
      if (!ran) this.frame = id;
    }
  }

  /** Computes and writes one frame (also run synchronously by end()). */
  private step(): void {
    const a = this.active;
    if (a === undefined) return;
    const z = this.view.zoom() || 1;
    const dx = (a.x - a.x0) / z;
    const dy = (a.y - a.y0) / z;
    if (dx !== 0 || dy !== 0) a.moved = true;
    const canvas = this.layout.canvasSize;
    const snap = this.layout.snap;
    if (a.kind === "move") {
      a.rect = snapMove({ ...a.start, x: a.start.x + dx, y: a.start.y + dy }, a.others, canvas, snap);
      const detaching = this.view.shouldDetach?.(a.x, a.y) === true;
      if (detaching !== a.detaching) {
        a.detaching = detaching;
        this.view.setDetaching?.(a.id, detaching);
      }
      if (detaching) {
        a.dock = null;
        this.view.preview?.(null);
      } else {
        const pt = this.view.canvasPoint?.(a.x, a.y);
        a.dock = pt === undefined ? null : dockZoneAt(pt.x, pt.y, canvas);
        this.view.preview?.(a.dock === null ? null : dockRect(a.dock, canvas));
      }
    } else {
      a.rect = snapResize(a.start, a.kind, dx, dy, a.others, canvas, snap);
    }
    const el = this.view.elementOf(a.id);
    if (el === undefined) return;
    const tx = a.rect.x - a.start.x;
    const ty = a.rect.y - a.start.y;
    el.style.setProperty("transform", `translate3d(${tx}px, ${ty}px, 0)`);
    if (a.kind !== "move") {
      el.style.setProperty("width", `${a.rect.w}px`);
      el.style.setProperty("height", `${a.rect.h}px`);
    }
  }

  private finish(): Active | undefined {
    const a = this.active;
    this.active = undefined;
    this.frame = undefined;
    document.body.classList.remove("is-gesturing");
    this.view.preview?.(null);
    if (a !== undefined) {
      if (a.detaching) this.view.setDetaching?.(a.id, false);
      const el = this.view.elementOf(a.id);
      el?.style.removeProperty("transform");
      if (el !== undefined && a.kind !== "move") {
        el.style.setProperty("width", `${a.start.w}px`);
        el.style.setProperty("height", `${a.start.h}px`);
      }
    }
    return a;
  }

  /** commitRect or dockPanel: exactly one undo entry (none when nothing moved). */
  end(): void {
    if (this.active !== undefined) this.step();
    const a = this.finish();
    if (a === undefined || !a.moved) return;
    if (a.kind === "move" && a.detaching && this.view.onDetachGesture !== undefined) {
      this.view.onDetachGesture(a.id, a.start, a.screenX, a.screenY);
    } else if (a.kind === "move" && a.dock !== null) {
      this.layout.dockPanel(a.id, a.dock);
    } else {
      this.layout.commitRect(a.id, a.rect);
    }
  }

  /** Esc during a gesture: restore, no undo entry. */
  cancel(): void {
    this.finish();
  }
}
