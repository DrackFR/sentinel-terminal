// SQQ Builder (placeholder; replaced by the full guided composer).
import { el } from "../shared/dom";
import type { SqqBuilderMount, SqqEnv } from "./api";

export function mountSqqBuilder(container: HTMLElement, _env: SqqEnv): SqqBuilderMount {
  let text = "";
  const root = el("div", "sq-sqqb");
  const pre = el("pre", "sq-code");
  root.append(pre);
  container.append(root);
  return {
    load(t) {
      text = t;
      pre.textContent = t;
    },
    text: () => text,
    focus() {
      root.focus();
    },
    setVisible(v) {
      root.hidden = !v;
    },
    unmount() {
      root.remove();
    },
  };
}
