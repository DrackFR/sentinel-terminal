// Studio UI primitives the UI kit does not provide yet (accordion, progress bar, status badge).
// Kit gaps are recorded in the SPEC-0016 M1 handoff; these compose kit classes and tokens only.
import { icon } from "../../../ui";
import { Disposer, el } from "./dom";

let accSeq = 0;

export interface AccordionSection {
  readonly id: string;
  readonly title: string;
  readonly body: HTMLElement;
  readonly collapsed?: boolean;
}

export interface Accordion {
  readonly el: HTMLElement;
  isCollapsed(id: string): boolean;
  destroy(): void;
}

/** Hairline accordion: 22px header buttons (aria-expanded), one body per section. */
export function Accordion(sections: readonly AccordionSection[], onToggle?: (id: string, collapsed: boolean) => void): Accordion {
  const d = new Disposer();
  const root = el("div", "sq-accordion");
  const state = new Map<string, boolean>();
  for (const s of sections) {
    const sec = el("section", "sq-accordion__section");
    sec.dataset["section"] = s.id;
    const head = el("button", "sq-accordion__head");
    head.type = "button";
    accSeq += 1;
    const bodyId = `sq-acc-${accSeq}`;
    head.setAttribute("aria-controls", bodyId);
    const chev = el("span", "sq-accordion__chev");
    const title = el("span", "sq-accordion__title", s.title);
    head.append(chev, title);
    const body = el("div", "sq-accordion__body");
    body.id = bodyId;
    body.append(s.body);
    const paint = (collapsed: boolean): void => {
      state.set(s.id, collapsed);
      head.setAttribute("aria-expanded", String(!collapsed));
      body.hidden = collapsed;
      chev.replaceChildren(icon(collapsed ? "chevron-right" : "chevron-down", 10));
    };
    paint(s.collapsed === true);
    d.on(head, "click", () => {
      const next = !(state.get(s.id) ?? false);
      paint(next);
      onToggle?.(s.id, next);
    });
    sec.append(head, body);
    root.append(sec);
  }
  return {
    el: root,
    isCollapsed: (id) => state.get(id) ?? false,
    destroy() {
      d.dispose();
      root.remove();
    },
  };
}

export interface ProgressBar {
  readonly el: HTMLElement;
  set(done: number, total: number, message: string): void;
  destroy(): void;
}

/** 4px hairline progress track with an accent fill and a message ("37/50 completed"). */
export function ProgressBar(): ProgressBar {
  const root = el("div", "sq-progress");
  root.setAttribute("role", "progressbar");
  const track = el("span", "sq-progress__track");
  const fill = el("span", "sq-progress__fill");
  track.append(fill);
  const text = el("span", "sq-progress__text");
  text.setAttribute("aria-live", "polite");
  root.append(track, text);
  return {
    el: root,
    set(done, total, message) {
      const f = total > 0 ? Math.max(0, Math.min(1, done / total)) : 0;
      fill.style.setProperty("width", `${(f * 100).toFixed(1)}%`);
      root.setAttribute("aria-valuemin", "0");
      root.setAttribute("aria-valuemax", String(total));
      root.setAttribute("aria-valuenow", String(done));
      text.textContent = message;
    },
    destroy() {
      root.remove();
    },
  };
}

export type BadgeTone = "neutral" | "accent" | "live" | "warn" | "down";

/** Hairline status badge with an optional 5px dot (kernel chip, env/network badges). */
export function Badge(text: string, tone: BadgeTone = "neutral", opts: { dot?: boolean; title?: string } = {}): HTMLElement {
  const b = el("span", `sq-badge sq-badge--${tone}`);
  if (opts.dot === true) b.append(el("span", `sq-badge__dot sq-badge__dot--${tone}`));
  b.append(el("span", "sq-badge__text", text));
  if (opts.title !== undefined) b.title = opts.title;
  return b;
}

/** Updates a badge created by `Badge` in place. */
export function setBadge(b: HTMLElement, text: string, tone: BadgeTone): void {
  b.className = `sq-badge sq-badge--${tone}`;
  const dot = b.querySelector(".sq-badge__dot");
  if (dot !== null) dot.className = `sq-badge__dot sq-badge__dot--${tone}`;
  const t = b.querySelector(".sq-badge__text");
  if (t !== null) t.textContent = text;
}
