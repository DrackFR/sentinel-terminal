// Link-group menu of the panel header (SPEC-0020 §4.6): None, A, B, C, D with keyboard support.
import { openMenu } from "../ui/Menu";
import { TICKER_GROUPS, type TickerGroup } from "./layout";

export const LINK_GROUP_LABEL: Readonly<Record<TickerGroup, string>> = {
  None: "None",
  A: "Group A",
  B: "Group B",
  C: "Group C",
  D: "Group D",
};

export function openLinkGroupMenu(anchor: HTMLElement, current: TickerGroup, onPick: (g: TickerGroup) => void): { close(): void } {
  const order: TickerGroup[] = ["None", ...TICKER_GROUPS.filter((g) => g !== "None")];
  return openMenu(
    anchor,
    order.map((g) => ({ id: `group-${g}`, label: LINK_GROUP_LABEL[g], checked: g === current, onSelect: () => onPick(g) })),
    { width: 140, focusId: `group-${current}` },
  );
}
