// Checkbox (SPEC-0020 §4.12): checked = accent fill with a black tick.
import { icon } from "./icons";
import { Listeners, type UiComponent, h } from "./types";

export interface CheckboxProps {
  checked: boolean;
  label?: string;
  indeterminate?: boolean;
  disabled?: boolean;
  onChange: (checked: boolean) => void;
}

export function Checkbox(props: CheckboxProps): UiComponent<CheckboxProps> {
  let p = { ...props };
  const el = h("span", "ui-check");
  el.setAttribute("role", "checkbox");
  el.tabIndex = 0;
  const box = h("span", "ui-check__box");
  const text = h("span", "ui-check__label");
  el.append(box, text);
  const ls = new Listeners();
  const toggle = (): void => {
    if (p.disabled === true) return;
    p.checked = !p.checked;
    p.indeterminate = false;
    render();
    p.onChange(p.checked);
  };
  ls.on(el, "click", toggle);
  ls.on<KeyboardEvent>(el, "keydown", (ev) => {
    if (ev.key === " " || ev.key === "Enter") {
      ev.preventDefault();
      toggle();
    }
  });
  const render = (): void => {
    const mixed = p.indeterminate === true;
    box.className = `ui-check__box${p.checked ? " is-on" : ""}${mixed ? " is-mixed" : ""}`;
    box.replaceChildren(...(p.checked && !mixed ? [icon("check", 10)] : []));
    el.setAttribute("aria-checked", mixed ? "mixed" : String(p.checked));
    el.setAttribute("aria-disabled", String(p.disabled === true));
    text.textContent = p.label ?? "";
    text.hidden = p.label === undefined;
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
