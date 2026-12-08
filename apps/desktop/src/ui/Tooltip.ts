// Shared tooltip (SPEC-0020 §4.12): one element in the top layer, 400 ms delay, 11px.
import { placeFrame, uiLayer } from "./popover";

let tipEl: HTMLElement | undefined;
let timer: ReturnType<typeof setTimeout> | undefined;
let owner: HTMLElement | undefined;
let pendingFor: HTMLElement | undefined;

function hide(): void {
  if (timer !== undefined) {
    clearTimeout(timer);
    timer = undefined;
  }
  pendingFor = undefined;
  owner = undefined;
  if (tipEl !== undefined) {
    tipEl.hidden = true;
  }
}

function show(target: HTMLElement, text: string): void {
  if (!target.isConnected || text === "") {
    return;
  }
  if (tipEl === undefined) {
    tipEl = document.createElement("div");
    tipEl.className = "ui-tooltip";
    tipEl.setAttribute("role", "tooltip");
  }
  uiLayer().append(tipEl);
  tipEl.textContent = text;
  tipEl.hidden = false;
  owner = target;
  placeFrame(tipEl, target, "below");
}

/** The text currently shown (tests), or undefined when hidden. */
export function visibleTooltip(): string | undefined {
  return tipEl !== undefined && !tipEl.hidden ? (tipEl.textContent ?? "") : undefined;
}

export function attachTooltip(target: HTMLElement, text: string | (() => string), opts: { delayMs?: number } = {}): () => void {
  const delay = opts.delayMs ?? 400;
  const read = (): string => (typeof text === "function" ? text() : text);
  if (typeof text === "string") {
    target.dataset["tip"] = text;
  }
  const enter = (): void => {
    if (timer !== undefined) {
      clearTimeout(timer);
    }
    pendingFor = target;
    timer = setTimeout(() => {
      timer = undefined;
      pendingFor = undefined;
      show(target, read());
    }, delay);
  };
  const leave = (): void => {
    if (owner === target || pendingFor === target) {
      hide();
    }
  };
  target.addEventListener("mouseenter", enter);
  target.addEventListener("focus", enter);
  target.addEventListener("mouseleave", leave);
  target.addEventListener("blur", leave);
  target.addEventListener("mousedown", leave);
  return () => {
    target.removeEventListener("mouseenter", enter);
    target.removeEventListener("focus", enter);
    target.removeEventListener("mouseleave", leave);
    target.removeEventListener("blur", leave);
    target.removeEventListener("mousedown", leave);
    if (owner === target || pendingFor === target) {
      hide();
    }
    delete target.dataset["tip"];
  };
}
