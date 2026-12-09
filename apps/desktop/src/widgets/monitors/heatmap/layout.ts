// Squarified treemap layout of IMAP (SPEC-0021 §4.11, Q4). Pure and deterministic: no DOM, no clock.
// Items are sorted by value (descending, then key) and laid out with the Bruls–Huizing–van Wijk squarify
// rule. Non-positive or missing values take no area. Two levels: sectors, then members inside each sector
// below a header strip.

export interface Rect {
  readonly x: number;
  readonly y: number;
  readonly w: number;
  readonly h: number;
}

export interface Weighted {
  readonly key: string;
  readonly value: number;
}

function worst(row: readonly number[], side: number): number {
  let sum = 0;
  let max = 0;
  let min = Infinity;
  for (const a of row) {
    sum += a;
    if (a > max) max = a;
    if (a < min) min = a;
  }
  if (sum <= 0 || side <= 0) return Infinity;
  const s2 = sum * sum;
  const w2 = side * side;
  return Math.max((w2 * max) / s2, s2 / (w2 * min));
}

/** Rects per key; keys with a non-positive value, or an empty rect, get none. */
export function squarify(items: readonly Weighted[], rect: Rect): Map<string, Rect> {
  const out = new Map<string, Rect>();
  const live = items.filter((i) => Number.isFinite(i.value) && i.value > 0).sort((a, b) => b.value - a.value || (a.key < b.key ? -1 : a.key > b.key ? 1 : 0));
  if (live.length === 0 || rect.w <= 0 || rect.h <= 0) return out;
  const total = live.reduce((s, i) => s + i.value, 0);
  const scale = (rect.w * rect.h) / total;
  const areas = live.map((i) => i.value * scale);
  let { x, y, w, h } = rect;
  let row: number[] = [];
  let start = 0;
  const place = (): void => {
    const sum = row.reduce((s, a) => s + a, 0);
    if (w >= h) {
      const colW = h > 0 ? sum / h : 0;
      let cy = y;
      row.forEach((a, j) => {
        const ih = colW > 0 ? a / colW : 0;
        out.set((live[start + j] as Weighted).key, { x, y: cy, w: colW, h: ih });
        cy += ih;
      });
      x += colW;
      w -= colW;
    } else {
      const rowH = w > 0 ? sum / w : 0;
      let cx = x;
      row.forEach((a, j) => {
        const iw = rowH > 0 ? a / rowH : 0;
        out.set((live[start + j] as Weighted).key, { x: cx, y, w: iw, h: rowH });
        cx += iw;
      });
      y += rowH;
      h -= rowH;
    }
    start += row.length;
    row = [];
  };
  let i = 0;
  while (i < areas.length) {
    const a = areas[i] as number;
    const side = Math.min(w, h);
    if (row.length === 0 || worst([...row, a], side) <= worst(row, side)) {
      row.push(a);
      i += 1;
    } else place();
  }
  if (row.length > 0) place();
  return out;
}

export interface TreemapItem {
  readonly key: string;
  readonly group: string;
  readonly value: number | null;
}

export interface GroupBox {
  readonly name: string;
  readonly rect: Rect;
  readonly total: number;
  /** Area left for the members (below the header strip when it fits). */
  readonly inner: Rect;
}

export interface Treemap {
  readonly groups: readonly GroupBox[];
  readonly tiles: ReadonlyMap<string, Rect>;
}

/** Two-level layout: groups by total value, then members inside each group's inner rect. */
export function treemap(items: readonly TreemapItem[], rect: Rect, headerPx = 14, gap = 1): Treemap {
  const totals = new Map<string, number>();
  for (const it of items) {
    if (it.value === null || !Number.isFinite(it.value) || it.value <= 0) continue;
    totals.set(it.group, (totals.get(it.group) ?? 0) + it.value);
  }
  const groupRects = squarify(
    [...totals].map(([key, value]) => ({ key, value })),
    rect,
  );
  const groups: GroupBox[] = [];
  const tiles = new Map<string, Rect>();
  for (const [name, r] of groupRects) {
    const header = r.h > headerPx * 3 && r.w > 40 ? headerPx : 0;
    const inner = { x: r.x + gap, y: r.y + header + gap, w: Math.max(0, r.w - 2 * gap), h: Math.max(0, r.h - header - 2 * gap) };
    groups.push({ name, rect: r, total: totals.get(name) ?? 0, inner });
    const members = items.filter((it) => it.group === name && it.value !== null).map((it) => ({ key: it.key, value: it.value as number }));
    for (const [k, t] of squarify(members, inner)) tiles.set(k, t);
  }
  return { groups, tiles };
}

/** The key of the tile under (x, y), or null. */
export function hitTest(tiles: ReadonlyMap<string, Rect>, x: number, y: number): string | null {
  for (const [k, r] of tiles) if (x >= r.x && x < r.x + r.w && y >= r.y && y < r.y + r.h) return k;
  return null;
}

/** The 7-step heat index (−3…3) of a percent move against a full-scale move. */
export function heatIndex(v: number | null, fullScale: number): number {
  if (v === null || !Number.isFinite(v) || fullScale <= 0) return 0;
  return Math.max(-3, Math.min(3, Math.round((v / fullScale) * 3)));
}
