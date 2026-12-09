// "ƒx Indicators" (SPEC-0008 §4.4): a searchable menu over the §4.4.4 registry (VWAP disabled on
// D/W/M with its tooltip) plus a small per-indicator settings menu that validates parameters
// (MACD fast ≥ slow is rejected with an inline statement). Built on the kit popover and menu styles.
import { Button, Statement, TextInput, attachTooltip, openPopover } from "../../../../ui";
import type { PopoverHandle } from "../../../../ui/popover";
import type { ChartInterval } from "../core/types";
import type { IndicatorId, IndicatorParams } from "../indicators/registry";
import { INDICATOR_REGISTRY, getIndicator, indicatorAvailability, validateParams } from "../indicators/registry";
import type { ActiveIndicator } from "../indicators-view";

export interface IndicatorsMenuOptions {
  readonly interval: ChartInterval;
  readonly active: readonly ActiveIndicator[];
  onAdd(id: IndicatorId): void;
  onRemove(uid: string): void;
  /** Opens the settings menu of one active indicator. */
  onSettings(uid: string, anchor: HTMLElement): void;
}

export interface MenuHandle {
  readonly el: HTMLElement;
  close(): void;
}

function menuItem(label: string, opts: { id: string; key?: string; disabled?: boolean; on?: boolean }): HTMLButtonElement {
  const b = document.createElement("button");
  b.type = "button";
  b.className = "ui-menu__item";
  b.dataset["id"] = opts.id;
  b.tabIndex = -1;
  b.setAttribute("role", "menuitem");
  const slot = document.createElement("span");
  slot.className = "ui-menu__icon";
  const text = document.createElement("span");
  text.className = "ui-menu__text";
  text.textContent = label;
  b.append(slot, text);
  if (opts.key !== undefined) {
    const k = document.createElement("span");
    k.className = "ui-menu__key";
    k.textContent = opts.key;
    b.append(k);
  }
  if (opts.on === true) b.classList.add("is-on");
  if (opts.disabled === true) {
    b.classList.add("is-disabled");
    b.setAttribute("aria-disabled", "true");
  }
  return b;
}

function section(text: string): HTMLElement {
  const el = document.createElement("div");
  el.className = "ui-menu__label";
  el.textContent = text;
  return el;
}

export function indicatorInstanceLabel(a: ActiveIndicator): string {
  const def = getIndicator(a.id);
  if (def === undefined) return a.id;
  const nums = def.params.map((p) => String(a.params[p.key] ?? p.def));
  return nums.length === 0 ? def.label : `${def.label} (${nums.join(", ")})`;
}

/** Opens the searchable indicators menu. */
export function openIndicatorsMenu(anchor: HTMLElement, opts: IndicatorsMenuOptions): MenuHandle {
  const root = document.createElement("div");
  root.className = "chart-ind-menu";
  const search = TextInput({ value: "", placeholder: "Search indicators", size: "sm", label: "Search indicators" });
  search.el.classList.add("chart-ind-menu__search");
  const list = document.createElement("div");
  list.className = "ui-menu";
  list.setAttribute("role", "menu");
  root.append(search.el, list);
  const detach: (() => void)[] = [];
  let handle: PopoverHandle | undefined;

  const render = (query: string): void => {
    for (const d of detach.splice(0)) d();
    const q = query.trim().toLowerCase();
    const kids: HTMLElement[] = [];
    const active = opts.active.filter((a) => {
      const def = getIndicator(a.id);
      return q === "" || a.id.toLowerCase().includes(q) || (def?.label.toLowerCase().includes(q) ?? false);
    });
    if (active.length > 0) {
      kids.push(section("Active"));
      for (const a of active) {
        const row = menuItem(indicatorInstanceLabel(a), { id: `active:${a.uid}`, key: "Settings…", on: true });
        row.addEventListener("click", () => opts.onSettings(a.uid, anchor));
        kids.push(row);
      }
    }
    kids.push(section("Add"));
    let any = false;
    for (const def of INDICATOR_REGISTRY) {
      if (q !== "" && !def.id.toLowerCase().includes(q) && !def.label.toLowerCase().includes(q)) continue;
      any = true;
      const avail = indicatorAvailability(def.id, opts.interval);
      const row = menuItem(def.label, { id: def.id, key: def.pane === "price" ? "Overlay" : "Pane", disabled: !avail.enabled });
      if (avail.enabled) {
        row.addEventListener("click", () => {
          handle?.close();
          opts.onAdd(def.id);
        });
      } else {
        detach.push(attachTooltip(row, avail.tooltip));
      }
      kids.push(row);
    }
    if (!any) {
      const none = document.createElement("div");
      none.className = "ui-menu__label";
      none.textContent = "No match";
      kids.push(none);
    }
    list.replaceChildren(...kids);
  };
  render("");
  search.update({ onInput: (v) => render(v) });

  root.addEventListener("keydown", (ev) => {
    if (ev.key !== "ArrowDown" && ev.key !== "ArrowUp") return;
    const items = [...list.querySelectorAll<HTMLElement>(".ui-menu__item:not(.is-disabled)")];
    if (items.length === 0) return;
    const idx = items.indexOf(document.activeElement as HTMLElement);
    const next = ev.key === "ArrowDown" ? (idx + 1) % items.length : idx <= 0 ? items.length - 1 : idx - 1;
    items[next]?.focus();
    ev.preventDefault();
    ev.stopPropagation();
  });

  handle = openPopover(anchor, root, {
    className: "ui-popover--menu chart-ind-popover",
    width: 260,
    onClose: () => {
      for (const d of detach.splice(0)) d();
      search.destroy();
    },
  });
  search.input.focus();
  return handle;
}

export interface IndicatorSettingsOptions {
  readonly active: ActiveIndicator;
  /** Applies validated parameters. */
  onApply(params: IndicatorParams): void;
  onRemove(): void;
}

/** Opens the small settings menu of one indicator; invalid values show the registry's statement inline. */
export function openIndicatorSettings(anchor: HTMLElement, opts: IndicatorSettingsOptions): MenuHandle {
  const def = getIndicator(opts.active.id);
  const root = document.createElement("div");
  root.className = "chart-ind-settings";
  const title = document.createElement("div");
  title.className = "ui-menu__label";
  title.textContent = indicatorInstanceLabel(opts.active);
  root.append(title);
  const values = new Map<string, string>();
  const parts: { destroy(): void }[] = [];
  for (const p of def?.params ?? []) {
    const row = document.createElement("label");
    row.className = "chart-ind-settings__row";
    const name = document.createElement("span");
    name.className = "chart-ind-settings__name";
    name.textContent = p.label;
    const v = String(opts.active.params[p.key] ?? p.def);
    values.set(p.key, v);
    const input = TextInput({
      value: v,
      kind: "number",
      size: "sm",
      min: p.min,
      max: p.max,
      step: p.step ?? 1,
      dp: p.int ? 0 : 1,
      label: p.label,
      onInput: (x) => values.set(p.key, x),
      onCommit: () => apply(),
    });
    input.input.dataset["param"] = p.key;
    parts.push(input);
    row.append(name, input.el);
    root.append(row);
  }
  if ((def?.params.length ?? 0) === 0) {
    const none = Statement({ lead: "No parameters.", size: "sm" });
    parts.push(none);
    root.append(none.el);
  }
  const msg = document.createElement("div");
  msg.className = "chart-ind-settings__msg";
  root.append(msg);
  const actionsRow = document.createElement("div");
  actionsRow.className = "chart-ind-settings__actions";
  const applyBtn = Button({ label: "Apply", variant: "glass", size: "sm", onClick: () => apply() });
  const removeBtn = Button({
    label: "Remove",
    variant: "ghost",
    size: "sm",
    onClick: () => {
      handle.close();
      opts.onRemove();
    },
  });
  parts.push(applyBtn, removeBtn);
  actionsRow.append(applyBtn.el, removeBtn.el);
  root.append(actionsRow);

  function apply(): void {
    const raw: Record<string, unknown> = {};
    for (const [k, v] of values) {
      const n = v.trim() === "" ? Number.NaN : Number(v);
      raw[k] = n;
    }
    const res = validateParams(opts.active.id, raw);
    if (!res.ok) {
      const st = Statement({ lead: res.statement, size: "sm" });
      msg.replaceChildren(st.el);
      return;
    }
    msg.replaceChildren();
    handle.close();
    opts.onApply(res.params);
  }

  const handle = openPopover(anchor, root, {
    className: "chart-ind-settings-popover",
    width: 220,
    onClose: () => {
      for (const p of parts) p.destroy();
    },
  });
  return handle;
}
