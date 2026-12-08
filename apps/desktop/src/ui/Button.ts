// Button (SPEC-0020 §4.12; base.css §12: sm 18px, md 22px, lg 28px).
import { type IconName, icon } from "./icons";
import { Listeners, type UiComponent, h } from "./types";

export interface ButtonProps {
  label?: string;
  icon?: IconName;
  variant: "primary" | "accent" | "glass" | "ghost" | "outline";
  size?: "sm" | "md" | "lg";
  iconOnly?: boolean;
  pressed?: boolean;
  disabled?: boolean;
  title?: string;
  onClick: (ev: MouseEvent) => void;
}

export function Button(props: ButtonProps): UiComponent<ButtonProps> & { readonly el: HTMLButtonElement } {
  let p = { ...props };
  const el = h("button", "ui-btn");
  el.type = "button";
  const ls = new Listeners();
  ls.on<MouseEvent>(el, "click", (ev) => {
    if (!p.disabled) p.onClick(ev);
  });
  const render = (): void => {
    el.className = `ui-btn ui-btn--${p.variant} ui-btn--${p.size ?? "md"}${p.iconOnly === true ? " ui-btn--icon" : ""}`;
    const kids: Node[] = [];
    if (p.icon !== undefined) kids.push(icon(p.icon, p.size === "sm" ? 10 : 12));
    if (p.label !== undefined && p.iconOnly !== true) kids.push(h("span", "ui-btn__label", p.label));
    el.replaceChildren(...kids);
    el.disabled = p.disabled === true;
    if (p.pressed !== undefined) el.setAttribute("aria-pressed", String(p.pressed));
    else el.removeAttribute("aria-pressed");
    const name = p.title ?? (p.iconOnly === true ? p.label : undefined);
    if (name !== undefined) el.setAttribute("aria-label", name);
    if (p.title !== undefined) el.title = p.title;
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
