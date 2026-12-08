// Select (SPEC-0020 §4.12): custom listbox on the shared popover, with type-ahead.
import { icon } from "./icons";
import { openPopover, type PopoverHandle } from "./popover";
import { Listeners, type UiComponent, h } from "./types";

export interface SelectProps<T extends string> {
  options: { value: T; label: string }[];
  value: T;
  label?: string;
  onChange: (value: T) => void;
}

export function Select<T extends string>(props: SelectProps<T>): UiComponent<SelectProps<T>> & { open(): void } {
  let p = { ...props };
  const el = h("button", "ui-select");
  el.type = "button";
  el.setAttribute("aria-haspopup", "listbox");
  el.setAttribute("aria-expanded", "false");
  const text = h("span", "ui-select__text");
  el.append(text, icon("chevron-down", 10));
  const ls = new Listeners();
  let pop: PopoverHandle | undefined;
  let typed = "";
  let typedAt = 0;
  const open = (): void => {
    if (pop !== undefined) {
      pop.close();
      return;
    }
    const list = h("div", "ui-listbox");
    list.setAttribute("role", "listbox");
    const items = p.options.map((o) => {
      const it = h("div", `ui-listbox__item${o.value === p.value ? " is-selected" : ""}`, o.label);
      it.setAttribute("role", "option");
      it.tabIndex = -1;
      it.dataset["value"] = o.value;
      it.setAttribute("aria-selected", String(o.value === p.value));
      it.addEventListener("click", () => pick(o.value));
      return it;
    });
    list.append(...items);
    let idx = Math.max(0, p.options.findIndex((o) => o.value === p.value));
    const focusAt = (i: number): void => {
      idx = (i + items.length) % items.length;
      items[idx]?.focus();
    };
    list.addEventListener("keydown", (ev) => {
      if (ev.key === "ArrowDown") focusAt(idx + 1);
      else if (ev.key === "ArrowUp") focusAt(idx - 1);
      else if (ev.key === "Enter" || ev.key === " ") {
        const o = p.options[idx];
        if (o !== undefined) pick(o.value);
      } else if (ev.key.length === 1) {
        const now = Date.now();
        typed = now - typedAt > 700 ? ev.key.toLowerCase() : typed + ev.key.toLowerCase();
        typedAt = now;
        const hit = p.options.findIndex((o) => o.label.toLowerCase().startsWith(typed));
        if (hit >= 0) focusAt(hit);
      } else return;
      ev.preventDefault();
    });
    el.setAttribute("aria-expanded", "true");
    pop = openPopover(el, list, {
      width: Math.max(120, el.getBoundingClientRect().width),
      onClose: () => {
        pop = undefined;
        el.setAttribute("aria-expanded", "false");
      },
    });
    focusAt(idx);
  };
  const pick = (v: T): void => {
    pop?.close();
    if (v !== p.value) {
      p.value = v;
      render();
      p.onChange(v);
    }
  };
  ls.on(el, "click", open);
  ls.on<KeyboardEvent>(el, "keydown", (ev) => {
    if (ev.key === "ArrowDown" || ev.key === "Enter" || ev.key === " ") {
      ev.preventDefault();
      open();
    }
  });
  const render = (): void => {
    text.textContent = p.options.find((o) => o.value === p.value)?.label ?? "";
    if (p.label !== undefined) el.setAttribute("aria-label", p.label);
  };
  render();
  return {
    el,
    open,
    update(next) {
      p = { ...p, ...next };
      render();
    },
    destroy() {
      pop?.close();
      ls.clear();
      el.remove();
    },
  };
}
