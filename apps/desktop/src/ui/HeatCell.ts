// Heat cell (SPEC-0020 §4.12): 7-step diverging ramp --heat-n3..p3.
import { type UiComponent, h } from "./types";

export type HeatStep = -3 | -2 | -1 | 0 | 1 | 2 | 3;

export function heatStep(v: number, scale: number): HeatStep {
  if (!Number.isFinite(v) || !Number.isFinite(scale) || scale <= 0) return 0;
  const s = Math.round((v / scale) * 3);
  return Math.max(-3, Math.min(3, s)) as HeatStep;
}

export interface HeatCellProps {
  value: number;
  scale: number;
  text: string;
}

const stepName = (s: HeatStep): string => (s === 0 ? "0" : s < 0 ? `n${-s}` : `p${s}`);

export function HeatCell(props: HeatCellProps): UiComponent<HeatCellProps> {
  let p = { ...props };
  const el = h("span");
  const render = (): void => {
    el.className = `ui-heat ui-heat--${stepName(heatStep(p.value, p.scale))}`;
    el.textContent = p.text;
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
