// Featured workflows gallery (placeholder; replaced by the card grid with canvas thumbnails).
import { el } from "../shared/dom";
import type { SquantTabEnv, TabMount } from "../shared/env";

export function mountFeatured(container: HTMLElement, _env: SquantTabEnv): TabMount {
  const root = el("div", "sq-featured");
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
