// Tabs (SPEC-0020 §4.12): title-size or function-size; 1px accent underline; arrow-key navigation.
import { Listeners, type UiComponent, h } from "./types";

export interface TabsProps {
  items: { id: string; label: string; chip?: string; disabled?: boolean }[];
  activeId: string;
  size: "title" | "function";
  onSelect: (id: string) => void;
}

export function Tabs(props: TabsProps): UiComponent<TabsProps> {
  let p = { ...props };
  const el = h("div");
  el.setAttribute("role", "tablist");
  const ls = new Listeners();
  ls.on<MouseEvent>(el, "click", (ev) => {
    const t = (ev.target as HTMLElement).closest<HTMLElement>("[data-id]");
    const id = t?.dataset["id"];
    if (id !== undefined && t?.getAttribute("aria-disabled") !== "true") choose(id, false);
  });
  ls.on<KeyboardEvent>(el, "keydown", (ev) => {
    const step = ev.key === "ArrowRight" ? 1 : ev.key === "ArrowLeft" ? -1 : 0;
    if (step === 0) return;
    ev.preventDefault();
    const list = p.items.filter((i) => i.disabled !== true);
    const idx = list.findIndex((i) => i.id === p.activeId);
    const next = list[(idx + step + list.length) % list.length];
    if (next !== undefined) choose(next.id, true);
  });
  const choose = (id: string, focus: boolean): void => {
    if (id === p.activeId) return;
    p.activeId = id;
    render(focus);
    p.onSelect(id);
  };
  const render = (focus = false): void => {
    el.className = `ui-tabs ui-tabs--${p.size}`;
    el.replaceChildren(
      ...p.items.map((i) => {
        const t = h("button", `ui-tabs__tab${i.id === p.activeId ? " is-active" : ""}`);
        t.type = "button";
        t.dataset["id"] = i.id;
        t.setAttribute("role", "tab");
        t.setAttribute("aria-selected", String(i.id === p.activeId));
        t.setAttribute("aria-disabled", String(i.disabled === true));
        t.tabIndex = i.id === p.activeId ? 0 : -1;
        if (i.chip !== undefined) t.append(h("span", "ui-chip ui-chip--code", i.chip));
        t.append(h("span", "ui-tabs__label", i.label));
        if (focus && i.id === p.activeId) queueMicrotask(() => t.focus());
        return t;
      }),
    );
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
