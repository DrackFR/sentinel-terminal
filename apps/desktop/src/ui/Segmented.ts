// Segmented control (SPEC-0020 §4.12) on --glass; active = --glass-strong + --text-strong.
import { Listeners, type UiComponent, h } from "./types";

export interface SegmentedProps {
  items: { id: string; label: string }[];
  activeId: string;
  onSelect: (id: string) => void;
  size?: "sm" | "md";
}

export function Segmented(props: SegmentedProps): UiComponent<SegmentedProps> {
  let p = { ...props };
  const el = h("div", "ui-seg");
  el.setAttribute("role", "radiogroup");
  const ls = new Listeners();
  ls.on<MouseEvent>(el, "click", (ev) => {
    const b = (ev.target as HTMLElement).closest<HTMLElement>("[data-id]");
    if (b !== null && b.dataset["id"] !== undefined) choose(b.dataset["id"], false);
  });
  ls.on<KeyboardEvent>(el, "keydown", (ev) => {
    const step = ev.key === "ArrowRight" ? 1 : ev.key === "ArrowLeft" ? -1 : 0;
    if (step === 0) return;
    ev.preventDefault();
    const idx = p.items.findIndex((i) => i.id === p.activeId);
    const next = p.items[(idx + step + p.items.length) % p.items.length];
    if (next !== undefined) choose(next.id, true);
  });
  const choose = (id: string, focus: boolean): void => {
    if (id === p.activeId) return;
    p.activeId = id;
    render(focus);
    p.onSelect(id);
  };
  const render = (focus = false): void => {
    el.className = `ui-seg${p.size === "sm" ? " ui-seg--sm" : ""}`;
    el.replaceChildren(
      ...p.items.map((i) => {
        const b = h("button", `ui-seg__item${i.id === p.activeId ? " is-on" : ""}`, i.label);
        b.type = "button";
        b.dataset["id"] = i.id;
        b.setAttribute("role", "radio");
        b.setAttribute("aria-checked", String(i.id === p.activeId));
        b.tabIndex = i.id === p.activeId ? 0 : -1;
        if (focus && i.id === p.activeId) queueMicrotask(() => b.focus());
        return b;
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
