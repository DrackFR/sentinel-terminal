// `WIDGETS` gallery (placeholder until the full gallery lands in this module).
import type { WidgetMountContext } from "../../../registry/contracts";
import { el } from "../shared/dom";

export function mountWidgetsGallery(container: HTMLElement, _ctx: WidgetMountContext): { unmount(): void; setVisible(v: boolean): void } {
  const root = el("div", "sq-gallery");
  container.append(root);
  return {
    setVisible(v) {
      root.hidden = !v;
    },
    unmount() {
      root.remove();
    },
  };
}
