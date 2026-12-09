// Studio tab (placeholder until the full shell lands in this module).
import { el } from "../shared/dom";
import type { SquantTabEnv, TabMount } from "../shared/env";

export interface StudioMount extends TabMount {
  openProject(projectId: string, path?: string): void;
  openSqqBuilder(initial?: { readonly text: string }): void;
}

export function mountStudio(container: HTMLElement, _env: SquantTabEnv): StudioMount {
  const root = el("div", "sq-studio");
  container.append(root);
  return {
    openProject() {},
    openSqqBuilder() {},
    setVisible(v) {
      root.hidden = !v;
    },
    unmount() {
      root.remove();
    },
  };
}
