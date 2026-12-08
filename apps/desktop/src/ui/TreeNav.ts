// TreeNav (SPEC-0020 §4.12): 20px rows, 11px uppercase section headers, accent active rule.
import { Checkbox } from "./Checkbox";
import { icon } from "./icons";
import { Listeners, type UiComponent, h } from "./types";

export interface TreeNavItem {
  id: string;
  label: string;
  checked?: boolean;
  disabled?: boolean;
}
export interface TreeNavSection {
  id: string;
  label: string;
  collapsed?: boolean;
  items: TreeNavItem[];
}
export interface TreeNavProps {
  sections: TreeNavSection[];
  activeId?: string;
  onSelect: (id: string) => void;
  onToggleCheck?: (id: string, checked: boolean) => void;
}

export function TreeNav(props: TreeNavProps): UiComponent<TreeNavProps> {
  let p = { ...props, sections: props.sections.map((s) => ({ ...s })) };
  const el = h("div", "ui-tree");
  el.setAttribute("role", "tree");
  const ls = new Listeners();
  let parts: { destroy(): void }[] = [];
  const rows = (): HTMLElement[] => [...el.querySelectorAll<HTMLElement>(".ui-tree__row")];
  ls.on<KeyboardEvent>(el, "keydown", (ev) => {
    const list = rows();
    const cur = document.activeElement instanceof HTMLElement ? list.indexOf(document.activeElement) : -1;
    const row = list[cur];
    if (ev.key === "ArrowDown" || ev.key === "ArrowUp") {
      ev.preventDefault();
      list[Math.min(list.length - 1, Math.max(0, cur + (ev.key === "ArrowDown" ? 1 : -1)))]?.focus();
    } else if ((ev.key === "ArrowLeft" || ev.key === "ArrowRight") && row?.dataset["section"] !== undefined) {
      ev.preventDefault();
      const sec = p.sections.find((s) => s.id === row.dataset["section"]);
      if (sec !== undefined) {
        sec.collapsed = ev.key === "ArrowLeft";
        render(sec.id);
      }
    } else if ((ev.key === "Enter" || ev.key === " ") && row !== undefined) {
      ev.preventDefault();
      row.click();
    }
  });
  const render = (focusSection?: string): void => {
    for (const c of parts) c.destroy();
    parts = [];
    el.replaceChildren();
    for (const s of p.sections) {
      const head = h("div", "ui-tree__row ui-tree__section");
      head.setAttribute("role", "treeitem");
      head.setAttribute("aria-expanded", String(s.collapsed !== true));
      head.tabIndex = -1;
      head.dataset["section"] = s.id;
      head.append(icon(s.collapsed === true ? "chevron-right" : "chevron-down", 10), h("span", "", s.label));
      head.addEventListener("click", () => {
        s.collapsed = s.collapsed !== true;
        render(s.id);
      });
      el.append(head);
      if (focusSection === s.id) queueMicrotask(() => head.focus());
      if (s.collapsed === true) continue;
      for (const it of s.items) {
        const row = h("div", `ui-tree__row ui-tree__item${it.id === p.activeId ? " is-active" : ""}${it.disabled === true ? " is-disabled" : ""}`);
        row.setAttribute("role", "treeitem");
        row.setAttribute("aria-selected", String(it.id === p.activeId));
        row.tabIndex = it.id === p.activeId ? 0 : -1;
        row.dataset["id"] = it.id;
        if (it.checked !== undefined && p.onToggleCheck !== undefined) {
          const toggle = p.onToggleCheck;
          const cb = Checkbox({ checked: it.checked, onChange: (c) => toggle(it.id, c) });
          cb.el.addEventListener("click", (e) => e.stopPropagation());
          parts.push(cb);
          row.append(cb.el);
        }
        row.append(h("span", "ui-tree__label", it.label));
        if (it.disabled !== true) {
          row.addEventListener("click", () => {
            p.activeId = it.id;
            render();
            p.onSelect(it.id);
          });
        }
        el.append(row);
      }
    }
    if (!el.querySelector('.ui-tree__row[tabindex="0"]')) el.querySelector<HTMLElement>(".ui-tree__row")?.setAttribute("tabindex", "0");
  };
  render();
  return {
    el,
    update(next) {
      p = { ...p, ...next };
      render();
    },
    destroy() {
      for (const c of parts) c.destroy();
      ls.clear();
      el.remove();
    },
  };
}
