// Popover top layer (SPEC-0020 §4.12): one `#ui-layer`, viewport-clamped placement, closes on Esc
// or an outside click and restores focus. Popovers stack; Esc closes only the topmost one.

export interface PopoverOptions {
  placement?: "below" | "above" | "right";
  width?: number;
  onClose?: () => void;
  /** Extra class on the popover frame (e.g. "ui-menu"). */
  className?: string;
  /** Focus the first focusable element of the content on open (default true). */
  autoFocus?: boolean;
  /** Horizontal alignment to the anchor for below/above placements (default "start"). */
  align?: "start" | "end";
}

export interface PopoverHandle {
  close(): void;
  readonly el: HTMLElement;
}

interface Open {
  readonly frame: HTMLElement;
  readonly anchor: HTMLElement;
  readonly close: () => void;
}

const stack: Open[] = [];
let listening = false;

export const UI_LAYER_ID = "ui-layer";

/** The single top layer (created on demand, re-attached after a body reset). */
export function uiLayer(doc: Document = document): HTMLElement {
  let layer = doc.getElementById(UI_LAYER_ID);
  if (layer === null) {
    layer = doc.createElement("div");
    layer.id = UI_LAYER_ID;
    layer.className = "ui-layer";
  }
  if (layer.parentElement !== doc.body) {
    doc.body.append(layer);
  }
  return layer;
}

function onKey(ev: Event): void {
  const k = ev as KeyboardEvent;
  if (k.key !== "Escape" || stack.length === 0) {
    return;
  }
  const top = stack[stack.length - 1] as Open;
  k.preventDefault();
  k.stopPropagation();
  top.close();
}

function onPointer(ev: Event): void {
  const t = ev.target as Node | null;
  for (let i = stack.length - 1; i >= 0; i -= 1) {
    const o = stack[i] as Open;
    if (t !== null && (o.frame.contains(t) || o.anchor.contains(t))) {
      return;
    }
    o.close();
  }
}

function listen(on: boolean): void {
  if (on === listening) {
    return;
  }
  listening = on;
  if (on) {
    document.addEventListener("keydown", onKey, true);
    document.addEventListener("mousedown", onPointer, true);
  } else {
    document.removeEventListener("keydown", onKey, true);
    document.removeEventListener("mousedown", onPointer, true);
  }
}

function px(v: number): string {
  return `${Math.round(v)}px`;
}

/** Positions `frame` next to `anchor`, clamped to the viewport. */
export function placeFrame(
  frame: HTMLElement,
  anchor: HTMLElement,
  placement: "below" | "above" | "right",
  width?: number,
  align: "start" | "end" = "start",
): void {
  const a = anchor.getBoundingClientRect();
  const vw = window.innerWidth || 1920;
  const vh = window.innerHeight || 1080;
  const w = width ?? (frame.offsetWidth || 200);
  const hgt = frame.offsetHeight || 0;
  let left = placement === "right" ? a.right + 2 : align === "end" ? a.right - w : a.left;
  let top = placement === "below" ? a.bottom + 2 : placement === "above" ? a.top - hgt - 2 : a.top;
  left = Math.max(0, Math.min(left, vw - w));
  top = Math.max(0, Math.min(top, Math.max(0, vh - hgt)));
  frame.style.setProperty("left", px(left));
  frame.style.setProperty("top", px(top));
  if (width !== undefined) {
    frame.style.setProperty("width", px(width));
  }
}

export function openPopover(anchor: HTMLElement, content: HTMLElement, opts: PopoverOptions = {}): PopoverHandle {
  const frame = document.createElement("div");
  frame.className = `ui-popover${opts.className !== undefined ? ` ${opts.className}` : ""}`;
  frame.append(content);
  uiLayer().append(frame);
  placeFrame(frame, anchor, opts.placement ?? "below", opts.width, opts.align ?? "start");
  const restoreTo = document.activeElement instanceof HTMLElement ? document.activeElement : anchor;
  let closed = false;
  const entry: Open = {
    frame,
    anchor,
    close: () => {
      if (closed) {
        return;
      }
      closed = true;
      const i = stack.indexOf(entry);
      if (i >= 0) {
        stack.splice(i, 1);
      }
      const hadFocus = frame.contains(document.activeElement);
      frame.remove();
      if (stack.length === 0) {
        listen(false);
      }
      const active = document.activeElement;
      if (restoreTo.isConnected && (hadFocus || active === null || active === document.body)) {
        restoreTo.focus();
      }
      opts.onClose?.();
    },
  };
  stack.push(entry);
  listen(true);
  if (opts.autoFocus !== false) {
    const first = frame.querySelector<HTMLElement>("input, button:not([disabled]), [tabindex]:not([tabindex='-1'])");
    first?.focus();
  }
  return { close: entry.close, el: frame };
}

export function openPopoverCount(): number {
  return stack.length;
}

/** Closes every open popover (tab switch, shell teardown). */
export function closeAllPopovers(): void {
  for (const o of [...stack].reverse()) {
    o.close();
  }
}
