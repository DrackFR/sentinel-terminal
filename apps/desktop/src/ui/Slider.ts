// Slider (SPEC-0020 §4.12): 1px track, accent-line fill, 8px accent knob; arrows step, PageUp/Down x10.
import { Listeners, type UiComponent, h } from "./types";

export interface SliderProps {
  value: number;
  min: number;
  max: number;
  step: number;
  label?: string;
  format?: (v: number) => string;
  onInput?: (v: number) => void;
  onChange: (v: number) => void;
}

export function Slider(props: SliderProps): UiComponent<SliderProps> {
  let p = { ...props };
  const el = h("div", "ui-slider");
  const label = h("span", "ui-slider__label");
  const track = h("span", "ui-slider__track");
  const fill = h("span", "ui-slider__fill");
  const knob = h("span", "ui-slider__knob");
  knob.setAttribute("role", "slider");
  knob.tabIndex = 0;
  const out = h("span", "ui-slider__value");
  track.append(fill, knob);
  el.append(label, track, out);
  const ls = new Listeners();
  const clampStep = (v: number): number => {
    const s = Math.round((v - p.min) / p.step) * p.step + p.min;
    return Math.min(p.max, Math.max(p.min, Number(s.toFixed(10))));
  };
  const set = (v: number, commit: boolean): void => {
    const nv = clampStep(v);
    if (nv !== p.value) {
      p.value = nv;
      render();
      p.onInput?.(nv);
    }
    if (commit) p.onChange(p.value);
  };
  ls.on<KeyboardEvent>(knob, "keydown", (ev) => {
    const big = p.step * 10;
    const delta: Record<string, number> = { ArrowRight: p.step, ArrowUp: p.step, ArrowLeft: -p.step, ArrowDown: -p.step, PageUp: big, PageDown: -big };
    if (ev.key === "Home") set(p.min, true);
    else if (ev.key === "End") set(p.max, true);
    else if (delta[ev.key] !== undefined) set(p.value + (delta[ev.key] as number), true);
    else return;
    ev.preventDefault();
  });
  const fromPointer = (clientX: number): number => {
    const r = track.getBoundingClientRect();
    const f = r.width > 0 ? (clientX - r.left) / r.width : 0;
    return p.min + Math.min(1, Math.max(0, f)) * (p.max - p.min);
  };
  ls.on<MouseEvent>(track, "mousedown", (ev) => {
    set(fromPointer(ev.clientX), false);
    const move = (e: MouseEvent): void => set(fromPointer(e.clientX), false);
    const up = (): void => {
      document.removeEventListener("mousemove", move);
      document.removeEventListener("mouseup", up);
      p.onChange(p.value);
    };
    document.addEventListener("mousemove", move);
    document.addEventListener("mouseup", up);
  });
  const render = (): void => {
    const f = p.max > p.min ? (p.value - p.min) / (p.max - p.min) : 0;
    fill.style.setProperty("width", `${f * 100}%`);
    knob.style.setProperty("left", `${f * 100}%`);
    knob.setAttribute("aria-valuemin", String(p.min));
    knob.setAttribute("aria-valuemax", String(p.max));
    knob.setAttribute("aria-valuenow", String(p.value));
    if (p.label !== undefined) knob.setAttribute("aria-label", p.label);
    label.textContent = p.label ?? "";
    label.hidden = p.label === undefined;
    out.textContent = p.format !== undefined ? p.format(p.value) : String(p.value);
  };
  render();
  return {
    el,
    update(next) {
      p = { ...p, ...next };
      render();
    },
    destroy() {
      ls.clear();
      el.remove();
    },
  };
}
