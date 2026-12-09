// Launchpad canvas host for one page (SPEC-0020 §4.5): keyed reconcile (only changed fields are
// written), zoom as CSS scale, maximize, dock preview, all-offscreen detection and pointer gestures.
import { getLogger } from "../telemetry/logger";
import { EmptyState } from "../ui/EmptyState";
import { type CanvasSize, GUTTER_PX, type Rect, anyVisible, isUsableCanvas, usableCanvas } from "./geometry";
import { dragOutRect, shouldDetachOnDragOut } from "./detached-geometry";
import { GestureController, type ResizeHandle } from "./interaction";
import type { ZoomLevel } from "./layout";
import { type PanelEnv, PanelView } from "./PanelView";
import type { PageModel } from "./workspace";

const log = getLogger("launchpad");

export const ZOOM_STEPS: readonly ZoomLevel[] = ["fit", 0.85, 1, 1.15, 1.3, 1.5];
export const OFFSCREEN_CHECK_MS = 320;

export interface LaunchpadEnv extends Omit<PanelEnv, "layout" | "beginGesture"> {
  /** Host size override (tests); default: the host's client size. */
  measureHost?: (host: HTMLElement) => CanvasSize;
  raf?: (cb: FrameRequestCallback) => number;
}

export function zoomLabel(z: ZoomLevel): string {
  return z === "fit" ? "Fit" : `${Math.round(z * 100)}%`;
}

export class LaunchpadView {
  /** Scroll container (the canvas host). */
  readonly el: HTMLElement;
  /** Scaled content holding the panels. */
  readonly canvas: HTMLElement;
  readonly gestures: GestureController;
  private readonly sizer: HTMLElement;
  private readonly ghost: HTMLElement;
  private readonly overlay: HTMLElement;
  private readonly views = new Map<string, PanelView>();
  private readonly unsubscribe: () => void;
  private readonly env: LaunchpadEnv;
  private offscreenTimer: ReturnType<typeof setTimeout> | undefined;
  private overlayShown = false;
  private overlayParts: { destroy(): void } | undefined;
  private active = false;
  private hydrated = false;
  private scale = 1;
  private lastMax: string | undefined;
  private docListeners: (() => void) | undefined;
  private readonly onScroll = (): void => this.scheduleOffscreenCheck();
  /** Host resize (window maximize, side panes): dock, tile, cascade, placement and "fit" follow it. */
  private readonly onHostResize = (): void => {
    if (this.active) this.measure();
  };
  private readonly resizeObserver: ResizeObserver | undefined;

  constructor(
    readonly page: PageModel,
    env: LaunchpadEnv,
  ) {
    this.env = env;
    this.el = document.createElement("div");
    this.el.className = "canvas-host";
    this.el.dataset["pageId"] = page.id;
    this.sizer = document.createElement("div");
    this.sizer.className = "canvas-sizer";
    this.canvas = document.createElement("div");
    this.canvas.className = "canvas";
    this.ghost = document.createElement("div");
    this.ghost.className = "snap-ghost";
    this.ghost.hidden = true;
    this.canvas.append(this.ghost);
    this.sizer.append(this.canvas);
    this.overlay = document.createElement("div");
    this.overlay.className = "canvas-offscreen";
    this.overlay.hidden = true;
    this.el.append(this.sizer, this.overlay);
    this.el.addEventListener("scroll", this.onScroll);
    if (typeof ResizeObserver === "function") {
      this.resizeObserver = new ResizeObserver(this.onHostResize);
      this.resizeObserver.observe(this.el);
    } else {
      globalThis.addEventListener?.("resize", this.onHostResize);
    }
    this.gestures = new GestureController(
      page.layout,
      {
        elementOf: (id) => this.views.get(id)?.element,
        zoom: () => this.scale,
        canvasPoint: (cx, cy) => {
          const r = this.canvas.getBoundingClientRect();
          return { x: (cx - r.left) / this.scale, y: (cy - r.top) / this.scale };
        },
        preview: (rect) => this.preview(rect),
        shouldDetach: (cx, cy) =>
          env.detachPanel !== undefined &&
          shouldDetachOnDragOut(cx, cy, { width: globalThis.innerWidth ?? 0, height: globalThis.innerHeight ?? 0 }),
        setDetaching: (id, on) => {
          this.views.get(id)?.element.classList.toggle("panel--detaching", on);
        },
        onDetachGesture: (id, rect, sx, sy) => {
          env.detachPanel?.(id, dragOutRect(rect, sx, sy));
        },
      },
      env.raf,
    );
    this.unsubscribe = page.layout.subscribe(() => {
      if (this.hydrated) this.render();
    });
  }

  get layout(): PageModel["layout"] {
    return this.page.layout;
  }

  get isHydrated(): boolean {
    return this.hydrated;
  }

  get panelElements(): readonly HTMLElement[] {
    return [...this.views.values()].map((v) => v.element);
  }

  get panelViews(): readonly PanelView[] {
    return [...this.views.values()];
  }

  viewOf(id: string | undefined): PanelView | undefined {
    return id === undefined ? undefined : this.views.get(id);
  }

  get mountedCount(): number {
    return this.views.size;
  }

  get zoomScale(): number {
    return this.scale;
  }

  // --- lifecycle ------------------------------------------------------------
  setActive(active: boolean): void {
    this.active = active;
    this.el.hidden = !active;
    if (active && !this.hydrated) {
      this.hydrated = true;
    }
    if (this.hydrated) this.render();
    if (active) this.measure();
  }

  /** Unmounts every widget (state is kept in the model); the page remounts on activation. */
  dehydrate(): void {
    for (const v of this.views.values()) v.dispose();
    this.views.clear();
    this.hydrated = false;
    this.lastMax = undefined;
  }

  private hostSize(): CanvasSize {
    return this.env.measureHost?.(this.el) ?? { width: this.el.clientWidth, height: this.el.clientHeight };
  }

  /** Reads the host size into the model (unusable sizes are ignored by setCanvas). */
  measure(): void {
    const measured = this.hostSize();
    const win = { width: globalThis.innerWidth ?? 0, height: globalThis.innerHeight ?? 0 };
    const u = usableCanvas(measured, win);
    if (u.measured) this.layout.setCanvas(u.size);
    this.applyZoom();
    this.scheduleOffscreenCheck();
  }

  // --- reconcile ------------------------------------------------------------
  render(): void {
    if (!this.hydrated) return;
    const layout = this.layout;
    const panelEnv: PanelEnv = {
      ...this.env,
      layout,
      beginGesture: (id, kind, ev) => this.beginGesture(id, kind, ev),
    };
    const live = new Set<string>();
    const maxId = layout.maximizedId;
    for (const state of layout.panels) {
      live.add(state.id);
      let view = this.views.get(state.id);
      if (view === undefined) {
        view = new PanelView(state.id, panelEnv);
        this.views.set(state.id, view);
        this.canvas.append(view.element);
      }
      view.setMaximized(maxId === state.id);
      view.update(state);
      view.setVisible(this.active && (maxId === undefined || maxId === state.id));
    }
    for (const [id, view] of this.views) {
      if (!live.has(id)) {
        view.dispose();
        this.views.delete(id);
      }
    }
    if (maxId !== this.lastMax) {
      this.lastMax = maxId;
      this.el.classList.toggle("is-maximized", maxId !== undefined);
      if (maxId !== undefined) this.el.scrollTo?.(0, 0);
    }
    this.el.classList.toggle("is-locked", layout.locked);
    this.applyZoom();
    this.scheduleOffscreenCheck();
  }

  tick(): void {
    if (!this.active) return;
    for (const v of this.views.values()) v.tick();
  }

  // --- zoom ---------------------------------------------------------------
  private contentSize(): CanvasSize {
    const c = this.layout.canvasSize;
    let w = c.width;
    let h = c.height;
    for (const p of this.layout.panels) {
      w = Math.max(w, p.rect.x + p.rect.w + GUTTER_PX);
      h = Math.max(h, p.rect.y + p.rect.h + GUTTER_PX);
    }
    return { width: w, height: h };
  }

  private applyZoom(): void {
    const maximized = this.layout.maximizedId !== undefined;
    const content = maximized ? this.layout.canvasSize : this.contentSize();
    const z = this.layout.zoom;
    let scale = 1;
    if (!maximized) {
      if (z === "fit") {
        const host = this.hostSize();
        scale = isUsableCanvas(host) ? Math.min(1, host.width / content.width, host.height / content.height) : 1;
      } else {
        scale = z;
      }
    }
    this.scale = scale;
    const s = this.canvas.style;
    s.setProperty("width", `${content.width}px`);
    s.setProperty("height", `${content.height}px`);
    s.setProperty("transform", scale === 1 ? "none" : `scale(${scale})`);
    this.sizer.style.setProperty("width", `${Math.ceil(content.width * scale)}px`);
    this.sizer.style.setProperty("height", `${Math.ceil(content.height * scale)}px`);
  }

  // --- gestures -------------------------------------------------------------
  private beginGesture(id: string, kind: "move" | ResizeHandle, ev: MouseEvent): void {
    if (this.layout.locked || this.layout.maximizedId !== undefined) return;
    ev.preventDefault();
    this.gestures.begin(id, kind, ev.clientX, ev.clientY, ev.screenX, ev.screenY);
    if (!this.gestures.isActive) return;
    const el = this.views.get(id)?.element;
    const pe = ev as MouseEvent & { pointerId?: number };
    if (el !== undefined && typeof pe.pointerId === "number") {
      try {
        el.setPointerCapture(pe.pointerId);
      } catch {
        // Mouse-event fallback (jsdom and synthetic events).
      }
    }
    const move = (e: MouseEvent): void => this.gestures.move(e.clientX, e.clientY, e.screenX, e.screenY);
    const up = (): void => {
      cleanup();
      this.gestures.end();
    };
    const key = (e: KeyboardEvent): void => {
      if (e.key === "Escape") {
        e.preventDefault();
        e.stopPropagation();
        cleanup();
        this.gestures.cancel();
      }
    };
    const cleanup = (): void => {
      document.removeEventListener("mousemove", move);
      document.removeEventListener("mouseup", up);
      document.removeEventListener("keydown", key, true);
      this.docListeners = undefined;
    };
    document.addEventListener("mousemove", move);
    document.addEventListener("mouseup", up);
    document.addEventListener("keydown", key, true);
    this.docListeners = cleanup;
  }

  private preview(rect: Rect | null): void {
    this.ghost.hidden = rect === null;
    if (rect === null) return;
    const s = this.ghost.style;
    s.setProperty("left", `${rect.x}px`);
    s.setProperty("top", `${rect.y}px`);
    s.setProperty("width", `${rect.w}px`);
    s.setProperty("height", `${rect.h}px`);
  }

  // --- all-offscreen detection ------------------------------------------------
  private scheduleOffscreenCheck(): void {
    if (this.offscreenTimer !== undefined) clearTimeout(this.offscreenTimer);
    this.offscreenTimer = undefined;
    // Nothing to detect on a hidden or unmeasured canvas (inactive page, jsdom).
    if (!this.active || this.layout.panels.length === 0 || !isUsableCanvas(this.hostSize())) return;
    this.offscreenTimer = setTimeout(() => {
      this.offscreenTimer = undefined;
      this.checkOffscreen();
    }, OFFSCREEN_CHECK_MS);
  }

  private checkOffscreen(): void {
    const host = this.hostSize();
    const panels = this.layout.panels;
    const eligible = this.active && isUsableCanvas(host) && panels.length > 0 && this.layout.maximizedId === undefined;
    const z = this.scale || 1;
    const viewport: Rect = { x: this.el.scrollLeft / z, y: this.el.scrollTop / z, w: host.width / z, h: host.height / z };
    const show = eligible && !anyVisible(panels.map((p) => p.rect), viewport);
    if (show === this.overlayShown) return;
    this.overlayShown = show;
    this.overlay.hidden = !show;
    this.overlayParts?.destroy();
    this.overlayParts = undefined;
    if (!show) {
      this.overlay.replaceChildren();
      return;
    }
    const n = panels.length;
    log.info("launchpad panels offscreen", { count: n });
    const empty = EmptyState({
      lead: "No panel is visible.",
      rest: `${n} ${n === 1 ? "panel is" : "panels are"} outside the visible area.`,
      actions: [
        { label: "Arrange panels", onClick: () => this.layout.tile(this.layout.preset.id) },
        {
          label: "Scroll to panels",
          onClick: () => {
            const minX = Math.min(...this.layout.panels.map((p) => p.rect.x));
            const minY = Math.min(...this.layout.panels.map((p) => p.rect.y));
            this.el.scrollTo?.(Math.max(0, minX - GUTTER_PX) * this.scale, Math.max(0, minY - GUTTER_PX) * this.scale);
            this.el.scrollLeft = Math.max(0, minX - GUTTER_PX) * this.scale;
            this.el.scrollTop = Math.max(0, minY - GUTTER_PX) * this.scale;
            this.scheduleOffscreenCheck();
          },
        },
      ],
    });
    this.overlayParts = empty;
    this.overlay.replaceChildren(empty.el);
  }

  get offscreenOverlayVisible(): boolean {
    return this.overlayShown;
  }

  destroy(): void {
    if (this.offscreenTimer !== undefined) clearTimeout(this.offscreenTimer);
    this.docListeners?.();
    this.gestures.cancel();
    this.unsubscribe();
    this.el.removeEventListener("scroll", this.onScroll);
    if (this.resizeObserver !== undefined) this.resizeObserver.disconnect();
    else globalThis.removeEventListener?.("resize", this.onHostResize);
    this.overlayParts?.destroy();
    this.dehydrate();
    this.el.remove();
  }
}
