// DES Stats card (SPEC-0008 §4.3): header STATS + chips FA › EM › ANR ›; key/values Price,
// Shares Out, Market Cap (Market Cap derived with the minor-unit rule, tooltip with the conversion).
import type { WidgetMountContext } from "../../../registry/contracts";
import { KeyValue } from "../../../ui";
import { h } from "../../../ui/types";
import { type Card, type Shortcut, type Tips, card, shortcutChip } from "./common";
import type { Cell } from "./derive";

export const STATS_TITLE = "STATS";
export const STATS_SHORTCUTS = ["FA", "EM", "ANR"] as const;
export const STATS_ROWS = ["Price", "Shares Out", "Market Cap"] as const;
export type StatsRow = (typeof STATS_ROWS)[number];

export interface StatsCard {
  readonly card: Card;
  set(row: StatsRow, cell: Cell): void;
  destroy(): void;
}

export function createStats(ctx: WidgetMountContext, tips: Tips): StatsCard {
  const c = card("stats", STATS_TITLE);
  c.head.append(h("span", "des-card__sp"));
  const chips: Shortcut[] = STATS_SHORTCUTS.map((code) => shortcutChip(ctx, code));
  for (const s of chips) c.head.append(s.el);

  const values = new Map<StatsRow, HTMLElement>();
  const rows = STATS_ROWS.map((key) => {
    const v = h("span", "des-v is-missing", "—");
    values.set(key, v);
    return { key, value: v };
  });
  const kv = KeyValue({ groups: [{ rows }], className: "des-kv" });
  kv.el.classList.add("des-stats");
  c.body.append(kv.el);

  return {
    card: c,
    set(row, cell) {
      const v = values.get(row);
      if (v === undefined) return;
      if (v.textContent !== cell.text) v.textContent = cell.text;
      v.classList.toggle("is-missing", cell.missing);
      tips.set(v, cell.tooltip);
    },
    destroy() {
      for (const s of chips) s.destroy();
      kv.destroy();
      c.el.remove();
    },
  };
}
