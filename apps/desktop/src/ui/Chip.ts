// Chip (SPEC-0020 §4.12): code (Unbounded micro on glass), tag (Inter label pill, removable) or status.
import { icon } from "./icons";
import { Listeners, type Tone, type UiComponent, h } from "./types";

export interface ChipProps {
  text: string;
  kind: "code" | "tag" | "status";
  tone?: Tone;
  active?: boolean;
  onClick?: () => void;
  onRemove?: () => void;
}

export function Chip(props: ChipProps): UiComponent<ChipProps> {
  let p = { ...props };
  const el = h("span");
  const ls = new Listeners();
  const render = (): void => {
    ls.clear();
    el.className = `ui-chip ui-chip--${p.kind} ui-chip--${p.tone ?? "neutral"}${p.active === true ? " is-active" : ""}`;
    el.replaceChildren(h("span", "ui-chip__text", p.text));
    if (p.onClick !== undefined) {
      el.setAttribute("role", "button");
      el.tabIndex = 0;
      const click = p.onClick;
      ls.on(el, "click", () => click());
      ls.on<KeyboardEvent>(el, "keydown", (ev) => {
        if (ev.key === "Enter" || ev.key === " ") {
          ev.preventDefault();
          click();
        }
      });
    } else {
      el.removeAttribute("role");
      el.removeAttribute("tabindex");
    }
    if (p.onRemove !== undefined) {
      const x = h("button", "ui-chip__remove");
      x.type = "button";
      x.setAttribute("aria-label", `Remove ${p.text}`);
      x.append(icon("close", 10));
      const remove = p.onRemove;
      ls.on<MouseEvent>(x, "click", (ev) => {
        ev.stopPropagation();
        remove();
      });
      el.append(x);
    }
  };
  render();
  return {
    el,
    update(next) {
      p = { ...p, ...next };
      render();
    },
    destroy() {
      ls.clear();
      el.remove();
    },
  };
}
