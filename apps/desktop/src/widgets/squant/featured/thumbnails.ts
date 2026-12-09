// Featured thumbnails (SPEC-0016 §4.12): deterministic Canvas mini-renders of each sample app's main
// output, computed from the seeded demo generators at default params. No image assets, no clock and
// no randomness: identical pixels on every render. Colours come from `readToken` only; the backing
// store is a fixed logical size × an integer device-pixel ratio, so card width never changes pixels.
// Data is decoded generically (column names and types), so generator changes degrade gracefully.
import { readToken } from "../../../ui";
import type { OutputKind } from "../apps/contracts";
import { initialValues } from "../apps/params";
import { OUTLINE_BOUNDS, worldOutline } from "../apps/world/outline";
import { findDemoApp } from "../demo/apps";
import { DEMO_BASE_SEED } from "../demo/apps/types";
import { DEMO_AS_OF } from "../demo/universe";
import { type DecodedColumn, type DecodedTable, decodeArrow } from "../shared/arrow";

/** Logical thumbnail size (CSS scales it to the card; 16:9). */
export const THUMB_W = 384;
export const THUMB_H = 216;
const PAD = 10;

export interface ThumbSource {
  readonly code: string;
  readonly kind: OutputKind;
  readonly table: DecodedTable;
}

const cache = new Map<string, ThumbSource | null>();

const norm = (code: string): string => code.replace(/^\./, "").toUpperCase();

/** The decoded main output of a sample app at default params (cached per code for the session). */
export function thumbnailSource(code: string): ThumbSource | undefined {
  const key = norm(code);
  if (cache.has(key)) return cache.get(key) ?? undefined;
  let src: ThumbSource | null = null;
  try {
    const app = findDemoApp(key);
    if (app !== undefined) {
      const run = app.generate(initialValues(app.spec), { seed: DEMO_BASE_SEED + app.appIndex, asOf: DEMO_AS_OF });
      const mainId = app.spec.outputs[0]?.id;
      const out = run.outputs.find((o) => o.id === mainId) ?? run.outputs[0];
      if (out !== undefined) src = { code: key, kind: out.kind, table: decodeArrow(out.arrow) };
    }
  } catch {
    src = null;
  }
  cache.set(key, src);
  return src ?? undefined;
}

/** Tests: forget decoded sources. */
export function clearThumbnailCache(): void {
  cache.clear();
}

// ---- Colours ----

interface Palette {
  readonly bg: string;
  readonly grid: string;
  readonly line: string;
  readonly faint: string;
  readonly muted: string;
  readonly up: string;
  readonly down: string;
  readonly empty: string;
  readonly heat: readonly string[];
  readonly series: readonly string[];
  readonly accent: string;
}

function palette(): Palette {
  return {
    bg: readToken("--bg"),
    grid: readToken("--line-soft"),
    line: readToken("--line"),
    faint: readToken("--text-faint"),
    muted: readToken("--text-muted"),
    up: readToken("--up"),
    down: readToken("--down"),
    empty: readToken("--surface-3"),
    accent: readToken("--accent"),
    heat: (["--heat-n3", "--heat-n2", "--heat-n1", "--heat-0", "--heat-p1", "--heat-p2", "--heat-p3"] as const).map((t) => readToken(t)),
    series: (["--series-1", "--series-2", "--series-3", "--series-4", "--series-5", "--series-6", "--series-7", "--series-8"] as const).map((t) => readToken(t)),
  };
}

// ---- Column helpers ----

type Ctx = CanvasRenderingContext2D;
interface Box {
  readonly x: number;
  readonly y: number;
  readonly w: number;
  readonly h: number;
}

const nums = (c: DecodedColumn): number[] => c.values.map((v) => (typeof v === "number" ? v : Number.NaN));
const numeric = (t: DecodedTable): DecodedColumn[] => t.columns.filter((c) => c.numeric);
const finite = (xs: readonly number[]): number[] => xs.filter((v) => Number.isFinite(v));
const byName = (cols: readonly DecodedColumn[], re: RegExp): DecodedColumn | undefined => cols.find((c) => re.test(c.name));

function extent(xs: readonly number[]): [number, number] {
  let lo = Infinity;
  let hi = -Infinity;
  for (const v of xs) {
    if (!Number.isFinite(v)) continue;
    if (v < lo) lo = v;
    if (v > hi) hi = v;
  }
  if (!Number.isFinite(lo)) return [0, 1];
  if (lo === hi) return [lo - 1, hi + 1];
  return [lo, hi];
}

/** Heat step −3…3 for a standardised value. */
function heatIndex(z: number): number {
  if (!Number.isFinite(z)) return 3;
  const a = Math.abs(z);
  const s = a >= 1.6 ? 3 : a >= 0.8 ? 2 : a >= 0.25 ? 1 : 0;
  return 3 + Math.sign(z) * s;
}

function standardise(xs: readonly number[]): number[] {
  const f = finite(xs);
  if (f.length < 2) return xs.map(() => 0);
  const mean = f.reduce((a, b) => a + b, 0) / f.length;
  const sd = Math.sqrt(f.reduce((a, b) => a + (b - mean) ** 2, 0) / (f.length - 1)) || 1;
  return xs.map((v) => (Number.isFinite(v) ? (v - mean) / sd : Number.NaN));
}

const r1 = (v: number): number => Math.round(v * 10) / 10;

// ---- Painters ----

type Painter = (ctx: Ctx, t: DecodedTable, p: Palette, box: Box) => boolean;

/** Score / z matrix heat grid (FSCORE final scores, BONDRV pairwise z-matrix). */
const heatGrid: Painter = (ctx, t, p, box) => {
  const cols = numeric(t).filter((c) => !/rank|^n$|count|^pct|percentile/i.test(c.name)).slice(0, 24);
  if (cols.length === 0 || t.rows === 0) return false;
  const all = cols.flatMap(nums);
  const [lo, hi] = extent(all);
  // Already-standardised data (a z matrix) keeps its own scale; scores are standardised per column.
  const diverging = lo < 0 && hi > 0 && Math.max(-lo, hi) <= 8;
  const matrix = cols.map((c) => (diverging ? nums(c) : standardise(nums(c))));
  // At most 30 rows (the top of the table: outputs are ranked), so cells stay legible.
  const nRows = Math.min(t.rows, 30);
  // The longer dimension runs along the width.
  const transpose = nRows > cols.length;
  const nx = transpose ? nRows : cols.length;
  const ny = transpose ? cols.length : nRows;
  const gap = nx > 30 ? 1 : 2;
  const cw = (box.w - gap * (nx - 1)) / nx;
  const ch = (box.h - gap * (ny - 1)) / ny;
  for (let i = 0; i < nx; i += 1) {
    for (let j = 0; j < ny; j += 1) {
      const col = transpose ? j : i;
      const row = transpose ? i : j;
      const v = matrix[col]?.[row] ?? Number.NaN;
      ctx.fillStyle = Number.isFinite(v) ? (p.heat[heatIndex(v)] ?? p.empty) : p.empty;
      ctx.fillRect(r1(box.x + i * (cw + gap)), r1(box.y + j * (ch + gap)), r1(cw), r1(ch));
    }
  }
  return true;
};

/** Sorted signed bars (EQRV z vs sector / own history). */
const zBars: Painter = (ctx, t, p, box) => {
  const cols = numeric(t);
  const zc = byName(cols, /(^|_)z(_|$)|zscore|^z/i) ?? cols[cols.length - 1];
  if (zc === undefined || t.rows === 0) return false;
  const second = cols.find((c) => c !== zc && /(^|_)z(_|$)|zscore|^z/i.test(c.name));
  const vals = nums(zc);
  const order = vals.map((v, i) => [v, i] as const).filter(([v]) => Number.isFinite(v)).sort((a, b) => b[0] - a[0] || a[1] - b[1]);
  const lim = Math.max(2.5, ...order.map(([v]) => Math.abs(v)));
  const mid = box.y + box.h / 2;
  const sy = box.h / 2 / lim;
  ctx.strokeStyle = p.grid;
  ctx.lineWidth = 1;
  ctx.setLineDash([3, 3]);
  for (const g of [-2, 2]) {
    ctx.beginPath();
    ctx.moveTo(box.x, r1(mid - g * sy) + 0.5);
    ctx.lineTo(box.x + box.w, r1(mid - g * sy) + 0.5);
    ctx.stroke();
  }
  ctx.setLineDash([]);
  const n = order.length;
  const bw = box.w / Math.max(1, n);
  order.forEach(([v], k) => {
    ctx.fillStyle = v >= 0 ? p.up : p.down;
    const hgt = Math.max(1, Math.abs(v) * sy);
    ctx.fillRect(r1(box.x + k * bw + bw * 0.15), r1(v >= 0 ? mid - hgt : mid), r1(Math.max(1, bw * 0.7)), r1(hgt));
  });
  if (second !== undefined) {
    const sv = nums(second);
    ctx.fillStyle = p.accent;
    order.forEach(([, i], k) => {
      const v = sv[i];
      if (v === undefined || !Number.isFinite(v)) return;
      ctx.fillRect(r1(box.x + k * bw + bw / 2 - 1.5), r1(mid - Math.max(-lim, Math.min(lim, v)) * sy - 1.5), 3, 3);
    });
  }
  ctx.fillStyle = p.line;
  ctx.fillRect(box.x, r1(mid), box.w, 1);
  return true;
};

/** Numeric-x curves (OSCBT return densities). Wide (x, s1, s2…) or long (series, x, y) tables. */
const lines: Painter = (ctx, t, p, box) => {
  const cols = numeric(t);
  const label = t.columns.find((c) => !c.numeric && !c.temporal);
  let series: { name: string; xs: number[]; ys: number[] }[] = [];
  if (label !== undefined && cols.length === 2) {
    const [xc, yc] = cols as [DecodedColumn, DecodedColumn];
    const groups = new Map<string, { xs: number[]; ys: number[] }>();
    const xv = nums(xc);
    const yv = nums(yc);
    label.values.forEach((g, i) => {
      const k = String(g);
      const s = groups.get(k) ?? { xs: [], ys: [] };
      s.xs.push(xv[i] ?? Number.NaN);
      s.ys.push(yv[i] ?? Number.NaN);
      groups.set(k, s);
    });
    series = [...groups].map(([name, s]) => ({ name, ...s }));
  } else {
    const xc = t.columns.find((c) => c.temporal) ?? cols[0];
    if (xc === undefined) return false;
    const xs = nums(xc);
    series = cols.filter((c) => c !== xc).slice(0, 4).map((c) => ({ name: c.name, xs, ys: nums(c) }));
  }
  series = series.filter((s) => finite(s.ys).length > 1).slice(0, 4);
  if (series.length === 0) return false;
  const [x0, x1] = extent(series.flatMap((s) => s.xs));
  const [, yMax] = extent(series.flatMap((s) => s.ys));
  const [yMinRaw] = extent(series.flatMap((s) => s.ys));
  const y0 = Math.min(0, yMinRaw);
  const sx = (v: number): number => box.x + ((v - x0) / (x1 - x0)) * box.w;
  const sy = (v: number): number => box.y + box.h - ((v - y0) / (yMax - y0 || 1)) * box.h;
  ctx.fillStyle = p.line;
  ctx.fillRect(box.x, r1(sy(0)), box.w, 1);
  const zeroX = x0 < 0 && x1 > 0 ? sx(0) : undefined;
  if (zeroX !== undefined) {
    ctx.fillStyle = p.grid;
    ctx.fillRect(r1(zeroX), box.y, 1, box.h);
  }
  series.forEach((s, k) => {
    const colour = p.series[k % p.series.length] ?? p.accent;
    const pts = s.xs.map((x, i) => [x, s.ys[i] ?? Number.NaN] as const).filter(([x, y]) => Number.isFinite(x) && Number.isFinite(y));
    pts.sort((a, b) => a[0] - b[0]);
    if (pts.length < 2) return;
    if (k === 0) {
      ctx.globalAlpha = 0.14;
      ctx.fillStyle = colour;
      ctx.beginPath();
      ctx.moveTo(r1(sx(pts[0]?.[0] ?? x0)), r1(sy(y0)));
      for (const [x, y] of pts) ctx.lineTo(r1(sx(x)), r1(sy(y)));
      ctx.lineTo(r1(sx(pts[pts.length - 1]?.[0] ?? x1)), r1(sy(y0)));
      ctx.closePath();
      ctx.fill();
      ctx.globalAlpha = 1;
    }
    ctx.strokeStyle = colour;
    ctx.lineWidth = 1.5;
    ctx.beginPath();
    pts.forEach(([x, y], i) => (i === 0 ? ctx.moveTo(r1(sx(x)), r1(sy(y))) : ctx.lineTo(r1(sx(x)), r1(sy(y)))));
    ctx.stroke();
  });
  return true;
};

/** Candles + overlays (TECHA); falls back to a close line when no OHLC columns exist. */
const candles: Painter = (ctx, t, p, box) => {
  const cols = numeric(t);
  const pick = (exact: RegExp, loose: RegExp): DecodedColumn | undefined => byName(cols, exact) ?? byName(cols, loose);
  const o = pick(/^(o|open)$/i, /open/i);
  const h = pick(/^(h|high)$/i, /high/i);
  const l = pick(/^(l|low)$/i, /low(?!er)/i);
  const c = pick(/^(c|close)$/i, /close|price|value/i);
  if (c === undefined) return lines(ctx, t, p, box);
  const n = Math.min(t.rows, 80);
  const start = t.rows - n;
  const slice = (col: DecodedColumn | undefined): number[] => (col === undefined ? [] : nums(col).slice(start));
  const cs = slice(c);
  const os = o !== undefined ? slice(o) : cs.map((v, i) => cs[i - 1] ?? v);
  const hs = h !== undefined ? slice(h) : cs.map((v, i) => Math.max(v, os[i] ?? v));
  const ls = l !== undefined ? slice(l) : cs.map((v, i) => Math.min(v, os[i] ?? v));
  const used = new Set([o, h, l, c]);
  const overlays = cols.filter((col) => !used.has(col) && /sma|ema|^ma(_|\d|$)|bb|band|upper|lower|mid/i.test(col.name)).slice(0, 4);
  const rsi = byName(cols, /rsi/i);
  const priceBox: Box = rsi !== undefined ? { ...box, h: box.h * 0.74 } : box;
  const [lo, hi] = extent([...ls, ...hs, ...overlays.flatMap((col) => slice(col))]);
  const sy = (v: number): number => priceBox.y + priceBox.h - ((v - lo) / (hi - lo)) * priceBox.h;
  const step = box.w / n;
  ctx.fillStyle = p.grid;
  for (let g = 1; g < 4; g += 1) ctx.fillRect(box.x, r1(priceBox.y + (priceBox.h * g) / 4), box.w, 1);
  overlays.forEach((col, k) => {
    const vs = slice(col);
    const band = /bb|band|upper|lower/i.test(col.name);
    ctx.strokeStyle = band ? p.faint : (p.series[(k % 2) * 2] ?? p.accent);
    ctx.lineWidth = band ? 1 : 1.25;
    ctx.beginPath();
    let pen = false;
    vs.forEach((v, i) => {
      if (!Number.isFinite(v)) {
        pen = false;
        return;
      }
      const x = r1(box.x + i * step + step / 2);
      if (pen) ctx.lineTo(x, r1(sy(v)));
      else ctx.moveTo(x, r1(sy(v)));
      pen = true;
    });
    ctx.stroke();
  });
  for (let i = 0; i < n; i += 1) {
    const cv = cs[i] ?? Number.NaN;
    const ov = os[i] ?? cv;
    if (!Number.isFinite(cv) || !Number.isFinite(ov)) continue;
    const colour = cv >= ov ? p.up : p.down;
    const x = box.x + i * step;
    ctx.fillStyle = colour;
    ctx.fillRect(r1(x + step / 2 - 0.5), r1(sy(hs[i] ?? cv)), 1, r1(Math.max(1, sy(ls[i] ?? cv) - sy(hs[i] ?? cv))));
    const top = sy(Math.max(cv, ov));
    ctx.fillRect(r1(x + step * 0.18), r1(top), r1(Math.max(1, step * 0.64)), r1(Math.max(1, sy(Math.min(cv, ov)) - top)));
  }
  if (rsi !== undefined) {
    const vs = slice(rsi);
    const top = box.y + box.h * 0.8;
    const hgt = box.h * 0.2;
    const ry = (v: number): number => top + hgt - (v / 100) * hgt;
    ctx.fillStyle = p.grid;
    ctx.fillRect(box.x, r1(ry(70)), box.w, 1);
    ctx.fillRect(box.x, r1(ry(30)), box.w, 1);
    ctx.strokeStyle = p.series[2] ?? p.accent;
    ctx.lineWidth = 1;
    ctx.beginPath();
    let pen = false;
    vs.forEach((v, i) => {
      if (!Number.isFinite(v)) return;
      const x = r1(box.x + i * step + step / 2);
      if (pen) ctx.lineTo(x, r1(ry(v)));
      else ctx.moveTo(x, r1(ry(v)));
      pen = true;
    });
    ctx.stroke();
  }
  return true;
};

/** Bubble scatter (EARNMON surprise vs reaction, size by cap, colour by sector). */
const bubbles: Painter = (ctx, t, p, box) => {
  const cols = numeric(t);
  const xc = byName(cols, /surprise/i) ?? cols[0];
  const yc = byName(cols, /reaction|ret/i) ?? cols.find((c) => c !== xc);
  if (xc === undefined || yc === undefined || t.rows === 0) return false;
  const zc = byName(cols, /cap|size|weight/i);
  const groupCol = t.columns.find((c) => !c.numeric && !c.temporal && /sector|group|class/i.test(c.name));
  const groups = groupCol === undefined ? [] : [...new Set(groupCol.values.map(String))].sort();
  const xs = nums(xc);
  const ys = nums(yc);
  const zs = zc === undefined ? xs.map(() => 1) : nums(zc);
  const [x0, x1] = extent(xs);
  const [y0, y1] = extent(ys);
  const [, zMax] = extent(zs.map((v) => Math.abs(v)));
  const sx = (v: number): number => box.x + ((v - x0) / (x1 - x0)) * box.w;
  const sy = (v: number): number => box.y + box.h - ((v - y0) / (y1 - y0)) * box.h;
  ctx.fillStyle = p.line;
  if (x0 < 0 && x1 > 0) ctx.fillRect(r1(sx(0)), box.y, 1, box.h);
  if (y0 < 0 && y1 > 0) ctx.fillRect(box.x, r1(sy(0)), box.w, 1);
  const idx = xs.map((_, i) => i).sort((a, b) => Math.abs(zs[b] ?? 0) - Math.abs(zs[a] ?? 0) || a - b);
  for (const i of idx) {
    const x = xs[i] ?? Number.NaN;
    const y = ys[i] ?? Number.NaN;
    if (!Number.isFinite(x) || !Number.isFinite(y)) continue;
    const z = Math.abs(zs[i] ?? 1);
    const rad = 2 + 8 * Math.sqrt(Number.isFinite(z) && zMax > 0 ? z / zMax : 0.2);
    const g = groupCol === undefined ? 0 : groups.indexOf(String(groupCol.values[i]));
    ctx.globalAlpha = 0.72;
    ctx.fillStyle = p.series[Math.max(0, g) % p.series.length] ?? p.accent;
    ctx.beginPath();
    ctx.arc(r1(sx(x)), r1(sy(y)), r1(rad), 0, Math.PI * 2);
    ctx.fill();
  }
  ctx.globalAlpha = 1;
  return true;
};

/** World choropleth on the bundled outline (ECODASH latest value per country). */
const choropleth: Painter = (ctx, t, p, box) => {
  const isoCol = t.columns.find((c) => !c.numeric && c.values.length > 0 && c.values.filter((v) => typeof v === "string" && /^[A-Z]{3}$/.test(v)).length >= c.values.length / 2);
  const valCol = numeric(t)[0];
  if (isoCol === undefined || valCol === undefined) return false;
  const vals = nums(valCol);
  const ranked = finite(vals).sort((a, b) => a - b);
  const quantile = (v: number): number => {
    if (ranked.length < 2) return 0.5;
    let k = 0;
    while (k < ranked.length && (ranked[k] ?? 0) < v) k += 1;
    return k / (ranked.length - 1);
  };
  const level = new Map<string, number>();
  isoCol.values.forEach((iso, i) => {
    const v = vals[i] ?? Number.NaN;
    if (typeof iso === "string" && Number.isFinite(v)) level.set(iso, quantile(v));
  });
  const lonSpan = OUTLINE_BOUNDS.maxLon - OUTLINE_BOUNDS.minLon;
  const latSpan = OUTLINE_BOUNDS.maxLat - OUTLINE_BOUNDS.minLat;
  const scale = Math.min(box.w / lonSpan, box.h / latSpan);
  const ox = box.x + (box.w - lonSpan * scale) / 2;
  const oy = box.y + (box.h - latSpan * scale) / 2;
  for (const shape of worldOutline()) {
    const q = level.get(shape.iso3);
    ctx.beginPath();
    for (const ring of shape.rings) {
      for (let i = 0; i + 1 < ring.length; i += 2) {
        const x = r1(ox + ((ring[i] ?? 0) - OUTLINE_BOUNDS.minLon) * scale);
        const y = r1(oy + (OUTLINE_BOUNDS.maxLat - (ring[i + 1] ?? 0)) * scale);
        if (i === 0) ctx.moveTo(x, y);
        else ctx.lineTo(x, y);
      }
      ctx.closePath();
    }
    if (q === undefined) {
      ctx.fillStyle = p.empty;
      ctx.globalAlpha = 1;
    } else {
      ctx.fillStyle = p.accent;
      ctx.globalAlpha = Math.round((0.22 + 0.7 * q) * 100) / 100;
    }
    ctx.fill();
  }
  ctx.globalAlpha = 1;
  return true;
};

const BY_CODE: Readonly<Record<string, Painter>> = {
  FSCORE: heatGrid,
  OSCBT: lines,
  BONDRV: heatGrid,
  EQRV: zBars,
  ECODASH: choropleth,
  TECHA: candles,
  EARNMON: bubbles,
};

const BY_KIND: Partial<Record<OutputKind, Painter>> = {
  Table: heatGrid,
  Heatmap: heatGrid,
  Line: lines,
  TimeSeries: candles,
  Bar: zBars,
  Choropleth: choropleth,
  Scatter: bubbles,
};

function placeholder(ctx: Ctx, p: Palette, box: Box): void {
  ctx.fillStyle = p.grid;
  for (let g = 0; g <= 4; g += 1) ctx.fillRect(box.x, r1(box.y + (box.h * g) / 4), box.w, 1);
}

/** Integer device-pixel ratio (1 or 2) so the backing store is the same for a given display. */
export function thumbnailDpr(): number {
  const raw = typeof window !== "undefined" ? window.devicePixelRatio : 1;
  return raw >= 1.5 ? 2 : 1;
}

/**
 * Paints the thumbnail of `code` into `canvas` (sizes the backing store itself). Returns false when
 * no 2D context exists or the app has no usable output (a quiet placeholder grid is drawn instead).
 */
export function paintThumbnail(canvas: HTMLCanvasElement, code: string): boolean {
  const dpr = thumbnailDpr();
  canvas.width = THUMB_W * dpr;
  canvas.height = THUMB_H * dpr;
  const ctx = canvas.getContext("2d");
  if (ctx === null) return false;
  const p = palette();
  ctx.setTransform(dpr, 0, 0, dpr, 0, 0);
  ctx.globalAlpha = 1;
  ctx.fillStyle = p.bg;
  ctx.fillRect(0, 0, THUMB_W, THUMB_H);
  const box: Box = { x: PAD, y: PAD, w: THUMB_W - 2 * PAD, h: THUMB_H - 2 * PAD };
  const src = thumbnailSource(code);
  const painter = src === undefined ? undefined : (BY_CODE[src.code] ?? BY_KIND[src.kind]);
  let ok = false;
  if (src !== undefined && painter !== undefined) {
    ctx.save();
    try {
      ok = painter(ctx, src.table, p, box);
    } catch {
      ok = false;
    }
    ctx.restore();
  }
  if (!ok) {
    ctx.fillStyle = p.bg;
    ctx.fillRect(0, 0, THUMB_W, THUMB_H);
    placeholder(ctx, p, box);
  }
  return ok;
}

/** A canvas element with the thumbnail painted (CSS sizes it; `aria-label` describes it). */
export function thumbnailCanvas(code: string, label: string): HTMLCanvasElement {
  const canvas = document.createElement("canvas");
  canvas.className = "sq-thumb";
  canvas.setAttribute("role", "img");
  canvas.setAttribute("aria-label", label);
  canvas.dataset["code"] = code;
  paintThumbnail(canvas, code);
  return canvas;
}
