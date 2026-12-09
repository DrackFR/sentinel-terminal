// GRID model (SPEC-0021 §4.7, A3): pure cell geometry and per-cell summaries. The change is the last value
// against the host's base (previous close for 1D, first bar's open otherwise); missing values stay null.
import type { BarSeries } from "../data/datasets";
import type { GridItem } from "../data/universes/grid";
import { needsPersonalUse, NOT_KNOWN_AS_OF, reasonText } from "../shared/panel";

export const GRID_RANGES: readonly string[] = ["1D", "5D", "1M", "3M", "6M", "YTD", "1Y", "5Y"];
export const GRID_MIN_CELL_W = 168;
export const GRID_CELL_H = 96;

export interface CellRect {
  readonly x: number;
  readonly y: number;
  readonly w: number;
  readonly h: number;
}

/** Cells of a `count`-item page in a `width`-wide area: as many columns as fit (≥ 1), fixed row height. */
export function cellLayout(width: number, count: number, minW = GRID_MIN_CELL_W, cellH = GRID_CELL_H): { readonly cols: number; readonly cells: readonly CellRect[]; readonly height: number } {
  const cols = Math.max(1, Math.floor(Math.max(0, width) / minW));
  const w = width > 0 ? width / cols : minW;
  const cells: CellRect[] = [];
  for (let i = 0; i < count; i++) cells.push({ x: (i % cols) * w, y: Math.floor(i / cols) * cellH, w, h: cellH });
  return { cols, cells, height: Math.ceil(count / cols) * cellH };
}

export interface CellSummary {
  readonly item: GridItem;
  readonly closes: readonly number[];
  readonly last: number | null;
  /** Percent change against the base. */
  readonly chgPct: number | null;
  readonly base: number | null;
  readonly tone: "neutral" | "up" | "down";
  /** Shown instead of a chart when there are fewer than two bars. */
  readonly status: string | null;
  readonly personalUse: boolean;
}

export function cellSummary(item: GridItem, s: BarSeries | undefined): CellSummary {
  const closes = s?.close ?? [];
  const last = s?.last ?? (closes.length > 0 ? (closes[closes.length - 1] ?? null) : null);
  const base = s?.baseClose ?? null;
  const chgPct = last !== null && base !== null && base !== 0 ? (last / base - 1) * 100 : null;
  let status: string | null = null;
  if (closes.length < 2) {
    if (s === undefined || s.state === "pending" || s.reason === NOT_KNOWN_AS_OF) status = "loading…";
    else if (s.state === "unavailable") status = needsPersonalUse(s.reason) ? "needs personal use" : `no data (${reasonText(s.reason)})`;
    else status = "no bars in range";
  }
  return {
    item,
    closes,
    last,
    chgPct,
    base,
    tone: chgPct === null || chgPct === 0 ? "neutral" : chgPct > 0 ? "up" : "down",
    status,
    personalUse: s?.personalUse === true,
  };
}
