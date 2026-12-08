// Menu (SPEC-0020 §4.12): `openMenu(anchor, items)` on the popover layer. 22px items, optional
// icon, shortcut, check state and disabled reason; arrow keys, Home/End, Enter/Space, Esc.
import { type IconName, icon } from "./icons";
import { openPopover } from "./popover";
import { attachTooltip } from "./Tooltip";

export type MenuItem =
  | {
      readonly id: string;
      readonly label: string;
      readonly shortcut?: string;
      readonly icon?: IconName;
      readonly checked?: boolean;
      readonly disabled?: boolean;
      readonly disabledReason?: string;
      readonly danger?: boolean;
      readonly onSelect: () => void;
    }
  | { readonly separator: true }
  | { readonly section: string };

export interface MenuOptions {
  width?: number;
  placement?: "below" | "above" | "right";
  align?: "start" | "end";
  /** Item id to focus on open (default: the first enabled item). */
  focusId?: string;
  onClose?: () => void;
}

export function openMenu(anchor: HTMLElement, items: readonly MenuItem[], opts: MenuOptions = {}): { close(): void; readonly el: HTMLElement } {
  const root = document.createElement("div");
  root.className = "ui-menu";
  root.setAttribute("role", "menu");
  const enabled: HTMLElement[] = [];
  const detach: (() => void)[] = [];
  let handle: { close(): void; el: HTMLElement } | undefined;

  for (const item of items) {
    if ("separator" in item) {
      const sep = document.createElement("div");
      sep.className = "ui-menu__sep";
      sep.setAttribute("role", "separator");
      root.append(sep);
      continue;
    }
    if ("section" in item) {
      const lbl = document.createElement("div");
      lbl.className = "ui-menu__label";
      lbl.textContent = item.section;
      root.append(lbl);
      continue;
    }
    const mi = document.createElement("button");
    mi.type = "button";
    mi.className = "ui-menu__item";
    mi.dataset["id"] = item.id;
    mi.tabIndex = -1;
    mi.setAttribute("role", item.checked !== undefined ? "menuitemcheckbox" : "menuitem");
    if (item.checked !== undefined) {
      mi.setAttribute("aria-checked", item.checked ? "true" : "false");
      mi.classList.toggle("is-on", item.checked);
    }
    if (item.danger === true) {
      mi.classList.add("is-danger");
    }
    const ic = item.icon !== undefined ? icon(item.icon, 12) : item.checked === true ? icon("check", 12) : undefined;
    const slot = document.createElement("span");
    slot.className = "ui-menu__icon";
    if (ic !== undefined) {
      slot.append(ic);
    }
    const text = document.createElement("span");
    text.className = "ui-menu__text";
    text.textContent = item.label;
    mi.append(slot, text);
    if (item.shortcut !== undefined) {
      const k = document.createElement("span");
      k.className = "ui-menu__key";
      k.textContent = item.shortcut;
      mi.append(k);
    }
    if (item.disabled === true) {
      mi.setAttribute("aria-disabled", "true");
      mi.classList.add("is-disabled");
      if (item.disabledReason !== undefined) {
        detach.push(attachTooltip(mi, item.disabledReason));
      }
    } else {
      enabled.push(mi);
      mi.addEventListener("click", () => {
        handle?.close();
        item.onSelect();
      });
    }
    root.append(mi);
  }

  const focusAt = (i: number): void => {
    const n = enabled.length;
    if (n === 0) {
      return;
    }
    enabled[((i % n) + n) % n]?.focus();
  };
  root.addEventListener("keydown", (ev) => {
    const idx = enabled.indexOf(document.activeElement as HTMLElement);
    switch (ev.key) {
      case "ArrowDown":
        focusAt(idx + 1);
        break;
      case "ArrowUp":
        focusAt(idx < 0 ? -1 : idx - 1);
        break;
      case "Home":
        focusAt(0);
        break;
      case "End":
        focusAt(-1);
        break;
      case "Tab":
        // Focus stays trapped inside the menu.
        focusAt(ev.shiftKey ? idx - 1 : idx + 1);
        break;
      default:
        return;
    }
    ev.preventDefault();
    ev.stopPropagation();
  });

  handle = openPopover(anchor, root, {
    className: "ui-popover--menu",
    autoFocus: false,
    ...(opts.placement !== undefined ? { placement: opts.placement } : {}),
    ...(opts.width !== undefined ? { width: opts.width } : {}),
    ...(opts.align !== undefined ? { align: opts.align } : {}),
    onClose: () => {
      for (const d of detach) d();
      opts.onClose?.();
    },
  });
  const preferred = opts.focusId === undefined ? -1 : enabled.findIndex((e) => e.dataset["id"] === opts.focusId);
  focusAt(Math.max(0, preferred));
  return handle;
}
