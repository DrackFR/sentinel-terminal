// Radio group (SPEC-0020 §4.12): 11px ring, checked = accent ring + dot; arrow keys move.
import { attachTooltip } from "./Tooltip";
import { Listeners, type UiComponent, h } from "./types";

export interface RadioItem<T extends string> {
  value: T;
  label: string;
  disabled?: boolean;
  disabledReason?: string;
}
export interface RadioProps<T extends string> {
  items: RadioItem<T>[];
  value: T;
  onChange: (value: T) => void;
}

export function Radio<T extends string>(props: RadioProps<T>): UiComponent<RadioProps<T>> {
  let p = { ...props };
  const el = h("div", "ui-radio");
  el.setAttribute("role", "radiogroup");
  const ls = new Listeners();
  const tips: (() => void)[] = [];
  const select = (v: T, focus: boolean): void => {
    if (p.value === v) return;
    p.value = v;
    render(focus);
    p.onChange(v);
  };
  const enabled = (): RadioItem<T>[] => p.items.filter((i) => i.disabled !== true);
  ls.on<KeyboardEvent>(el, "keydown", (ev) => {
    const list = enabled();
    const idx = list.findIndex((i) => i.value === p.value);
    const step = ev.key === "ArrowRight" || ev.key === "ArrowDown" ? 1 : ev.key === "ArrowLeft" || ev.key === "ArrowUp" ? -1 : 0;
    if (step === 0 || list.length === 0) return;
    ev.preventDefault();
    const next = list[(idx + step + list.length) % list.length] as RadioItem<T>;
    select(next.value, true);
  });
  const render = (focus = false): void => {
    for (const t of tips.splice(0)) t();
    el.replaceChildren();
    for (const item of p.items) {
      const on = item.value === p.value;
      const opt = h("span", `ui-radio__item${item.disabled === true ? " is-disabled" : ""}`);
      opt.setAttribute("role", "radio");
      opt.setAttribute("aria-checked", String(on));
      opt.setAttribute("aria-disabled", String(item.disabled === true));
      opt.tabIndex = on ? 0 : -1;
      opt.dataset["value"] = item.value;
      opt.append(h("span", `ui-radio__ring${on ? " is-on" : ""}`), h("span", "ui-radio__label", item.label));
      if (item.disabled !== true) opt.addEventListener("click", () => select(item.value, true));
      else if (item.disabledReason !== undefined) tips.push(attachTooltip(opt, item.disabledReason));
      el.append(opt);
      if (on && focus) opt.focus();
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
      for (const t of tips.splice(0)) t();
      ls.clear();
      el.remove();
    },
  };
}
