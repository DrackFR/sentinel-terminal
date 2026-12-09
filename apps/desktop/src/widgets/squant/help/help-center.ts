// Help Center (placeholder; replaced by Examples / User Guide / Reference / Learn).
import { el } from "../shared/dom";
import type { HelpSection, SquantTabEnv, TabMount } from "../shared/env";

export interface HelpCenterMount extends TabMount {
  open(section: HelpSection, articleId?: string): void;
}

export function mountHelpCenter(container: HTMLElement, _env: SquantTabEnv): HelpCenterMount {
  const root = el("div", "sq-help");
  container.append(root);
  return {
    open() {},
    setVisible(v) {
      root.hidden = !v;
    },
    unmount() {
      root.remove();
    },
  };
}
