// Resizable rail splitter: a 1px hairline with a 6px hit area, pointer drag and keyboard (arrows ±16
// px, Home/End to min/max). ARIA separator with value bounds.
import { Disposer, el } from "../shared/dom";

export interface SplitterOptions {
  readonly target: HTMLElement;
  readonly min: number;
  readonly max: number;
  readonly initial: number;
  /** "left": the target is left of the splitter (drag right grows); "right": the opposite. */
  readonly side: "left" | "right";
  readonly label: string;
}

export function createSplitter(o: SplitterOptions): { readonly el: HTMLElement; width(): number; destroy(): void } {
  const d = new Disposer();
  const bar = el("div", "sq-split");
  bar.setAttribute("role", "separator");
  bar.setAttribute("aria-orientation", "vertical");
  bar.setAttribute("aria-label", o.label);
  bar.setAttribute("aria-valuemin", String(o.min));
  bar.setAttribute("aria-valuemax", String(o.max));
  bar.tabIndex = 0;
  let w = o.initial;
  const set = (v: number): void => {
    w = Math.round(Math.max(o.min, Math.min(o.max, v)));
    o.target.style.setProperty("width", `${w}px`);
    bar.setAttribute("aria-valuenow", String(w));
  };
  set(w);
  d.on<PointerEvent>(bar, "pointerdown", (ev) => {
    ev.preventDefault();
    const x0 = ev.clientX;
    const w0 = w;
    bar.classList.add("is-dragging");
    const move = (e: PointerEvent): void => set(w0 + (o.side === "left" ? 1 : -1) * (e.clientX - x0));
    const up = (): void => {
      bar.classList.remove("is-dragging");
      window.removeEventListener("pointermove", move);
      window.removeEventListener("pointerup", up);
    };
    window.addEventListener("pointermove", move);
    window.addEventListener("pointerup", up);
    d.add(up);
  });
  d.on<KeyboardEvent>(bar, "keydown", (ev) => {
    const dir = o.side === "left" ? 1 : -1;
    if (ev.key === "ArrowRight") set(w + 16 * dir);
    else if (ev.key === "ArrowLeft") set(w - 16 * dir);
    else if (ev.key === "Home") set(o.min);
    else if (ev.key === "End") set(o.max);
    else return;
    ev.preventDefault();
  });
  return {
    el: bar,
    width: () => w,
    destroy() {
      d.dispose();
      bar.remove();
    },
  };
}
