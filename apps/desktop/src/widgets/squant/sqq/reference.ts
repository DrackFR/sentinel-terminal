// SQQ Reference (placeholder; replaced by the searchable registry reference).
import { el } from "../shared/dom";
import type { SqqEnv, SqqReferenceMount } from "./api";

export function mountSqqReference(container: HTMLElement, _env: SqqEnv): SqqReferenceMount {
  const root = el("div", "sq-sqqr");
  container.append(root);
  return {
    search() {},
    show() {},
    setVisible(v) {
      root.hidden = !v;
    },
    unmount() {
      root.remove();
    },
  };
}
