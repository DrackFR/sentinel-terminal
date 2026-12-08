// InlineBar (SPEC-0020 §4.12): 6px bar for contribution tables.
import { type Tone, type UiComponent, h } from "./types";

export interface InlineBarProps {
  value: number;
  min: number;
  max: number;
  diverging?: boolean;
  tone?: Tone;
}

export function InlineBar(props: InlineBarProps): UiComponent<InlineBarProps> {
  let p = { ...props };
  const el = h("span", "ui-ibar");
  const fill = h("i", "ui-ibar__fill");
  el.append(fill);
  el.setAttribute("role", "img");
  const render = (): void => {
    const span = p.max - p.min;
    const v = Number.isFinite(p.value) ? p.value : 0;
    const tone = p.tone ?? (v < 0 ? "down" : v > 0 ? "up" : "neutral");
    el.className = `ui-ibar${p.diverging === true ? " ui-ibar--div" : ""} ui-ibar--${tone}`;
    if (p.diverging === true) {
      const half = Math.max(Math.abs(p.min), Math.abs(p.max)) || 1;
      const w = Math.min(50, (Math.abs(v) / half) * 50);
      fill.style.setProperty("width", `${w}%`);
      fill.style.setProperty("left", v >= 0 ? "50%" : `${50 - w}%`);
    } else {
      const w = span > 0 ? Math.min(100, Math.max(0, ((v - p.min) / span) * 100)) : 0;
      fill.style.setProperty("width", `${w}%`);
      fill.style.setProperty("left", "0");
    }
    el.setAttribute("aria-label", String(v));
  };
  render();
  return {
    el,
    update(next) {
      p = { ...p, ...next };
      render();
    },
    destroy() {
      el.remove();
    },
  };
}
