// "Demo data" label (SPEC-0020 §4.12), bottom-right of a body or of the app.
import { type UiComponent, h } from "./types";

export function DemoBadge(): UiComponent<Record<string, never>> {
  const el = h("span", "ui-demo-badge", "Demo data");
  return {
    el,
    update() {
      /* static */
    },
    destroy() {
      el.remove();
    },
  };
}
