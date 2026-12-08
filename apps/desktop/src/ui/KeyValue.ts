// Key/value list (SPEC-0020 §4.12): dl, 11px uppercase faint labels, right-aligned tabular values.
import { type Tone, type UiComponent, h } from "./types";

export interface KeyValueRow {
  key: string;
  value: string | HTMLElement;
  tone?: Tone;
}
export interface KeyValueProps {
  groups: { title?: string; rows: KeyValueRow[] }[];
  dense?: boolean;
  className?: string;
}

export function KeyValue(props: KeyValueProps): UiComponent<KeyValueProps> {
  let p = { ...props };
  const el = h("div", "ui-kv");
  const render = (): void => {
    el.className = `ui-kv${p.dense === true ? " ui-kv--dense" : ""}`;
    const kids: HTMLElement[] = [];
    for (const g of p.groups) {
      if (g.title !== undefined) kids.push(h("div", "ui-kv__title", g.title));
      const dl = h("dl", `ui-kv__list${p.className !== undefined ? ` ${p.className}` : ""}`);
      for (const r of g.rows) {
        const dt = h("dt", "ui-kv__key", r.key);
        const dd = h("dd", `ui-kv__value ui-tone--${r.tone ?? "neutral"}`);
        if (typeof r.value === "string") dd.textContent = r.value;
        else dd.append(r.value);
        dl.append(dt, dd);
      }
      kids.push(dl);
    }
    el.replaceChildren(...kids);
  };
  render();
  return {
    el,
    update(next) {
      p = { ...p, ...next };
      render();
    },
    destroy() {
      el.remove();
    },
  };
}
