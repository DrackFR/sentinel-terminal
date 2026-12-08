// PanelToolbar (SPEC-0020 §4.12): 24px in-body controls row with a hairline bottom.
import { type UiComponent, h } from "./types";

export interface PanelToolbarProps {
  left: HTMLElement[];
  right?: HTMLElement[];
}

export function PanelToolbar(props: PanelToolbarProps): UiComponent<PanelToolbarProps> {
  let p = { ...props };
  const el = h("div", "ui-toolrow");
  el.setAttribute("role", "toolbar");
  const render = (): void => {
    const right = h("div", "ui-toolrow__right");
    right.append(...(p.right ?? []));
    el.replaceChildren(...p.left, right);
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
