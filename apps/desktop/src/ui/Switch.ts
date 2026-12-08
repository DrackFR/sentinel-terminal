// Switch (SPEC-0020 §4.12): 22x12 track; on = --accent-dim + accent knob.
import { Listeners, type UiComponent, h } from "./types";

export interface SwitchProps {
  on: boolean;
  label?: string;
  disabled?: boolean;
  onChange: (on: boolean) => void;
}

export function Switch(props: SwitchProps): UiComponent<SwitchProps> {
  let p = { ...props };
  const el = h("button", "ui-switch");
  el.type = "button";
  el.setAttribute("role", "switch");
  const track = h("span", "ui-switch__track");
  const text = h("span", "ui-switch__label");
  el.append(track, text);
  const ls = new Listeners();
  ls.on(el, "click", () => {
    if (p.disabled === true) return;
    p.on = !p.on;
    render();
    p.onChange(p.on);
  });
  const render = (): void => {
    track.className = `ui-switch__track${p.on ? " is-on" : ""}`;
    el.setAttribute("aria-checked", String(p.on));
    el.disabled = p.disabled === true;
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
