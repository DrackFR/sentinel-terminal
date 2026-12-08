// StatFigure (SPEC-0020 §4.12): label, Inter Tight 300 value, optional delta.
import { type Tone, type UiComponent, h } from "./types";

export interface StatFigureProps {
  label: string;
  value: string;
  unit?: string;
  delta?: { value: string; tone: Tone };
  size: "h2" | "h3";
}

export function StatFigure(props: StatFigureProps): UiComponent<StatFigureProps> {
  let p = { ...props };
  const el = h("div");
  const render = (): void => {
    el.className = `ui-stat ui-stat--${p.size}`;
    const v = h("div", "ui-stat__value", p.value);
    if (p.unit !== undefined) v.append(h("small", "ui-stat__unit", p.unit));
    el.replaceChildren(h("div", "ui-stat__label", p.label), v);
    if (p.delta !== undefined) el.append(h("div", `ui-stat__delta ui-tone--${p.delta.tone}`, p.delta.value));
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
