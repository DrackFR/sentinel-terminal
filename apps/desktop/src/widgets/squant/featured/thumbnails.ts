// Featured thumbnails (SPEC-0016 §4.12): deterministic Canvas miniatures of each sample app's real
// outputs, computed from the seeded demo generators at default params. No image assets, no clock and
// no randomness: identical pixels on every render. Colours come from `readToken` only (series order,
// heat ramp, up/down for signed values); the backing store is a fixed logical size × an integer
// device-pixel ratio, so card width never changes pixels. Each sample has its own painter that draws
// a recognisable miniature of the app (labelled panes, ticks, legends); unknown apps fall back to a
// generic painter by output kind. Data is decoded generically (column names), so generator changes
// degrade to the fallback instead of failing.
import { readToken } from "../../../ui";
import type { OutputKind } from "../apps/contracts";
import { initialValues } from "../shared/params";
import { OUTLINE_BOUNDS, worldOutline } from "../shared/world/outline";
import { findDemoApp } from "../demo/apps";
import { DEMO_BASE_SEED } from "../demo/apps/types";
import { DEMO_AS_OF } from "../demo/universe";
import { type DecodedColumn, type DecodedTable, decodeArrow } from "../shared/arrow";

/** Logical thumbnail size (CSS scales it to the card; 16:9). */
export const THUMB_W = 480;
export const THUMB_H = 270;
const PAD = 12;

export interface ThumbOutput {
  readonly id: string;
  readonly kind: OutputKind;
  readonly title: string;
  readonly table: DecodedTable;
}

export interface ThumbSource {
  readonly code: string;
  /** Kind and decoded table of the app's main (first) output. */
  readonly kind: OutputKind;
  readonly table: DecodedTable;
  /** Every output of the default run, in spec order. */
  readonly outputs: readonly ThumbOutput[];
}

const cache = new Map<string, ThumbSource | null>();

const norm = (code: string): string => code.replace(/^\./, "").toUpperCase();

/** The outputs of a sample app at default params (generated once per code per session, decoded on demand). */
export function thumbnailSource(code: string): ThumbSource | undefined {
  const key = norm(code);
  if (cache.has(key)) return cache.get(key) ?? undefined;
  let src: ThumbSource | null = null;
  try {
    const app = findDemoApp(key);
    if (app !== undefined) {
      const run = app.generate(initialValues(app.spec), { seed: DEMO_BASE_SEED + app.appIndex, asOf: DEMO_AS_OF });
      // Outputs decode lazily: a painter only pays for the tables it draws.
      const outputs = run.outputs.map((o): ThumbOutput => {
        const spec = app.spec.outputs.find((s) => s.id === o.id);
        let decoded: DecodedTable | undefined;
        return {
          id: o.id,
          kind: o.kind,
          title: spec?.title ?? o.id,
          get table(): DecodedTable {
            decoded ??= decodeArrow(o.arrow);
            return decoded;
          },
        };
      });
      const mainId = app.spec.outputs[0]?.id;
      const main = outputs.find((o) => o.id === mainId) ?? outputs[0];
      if (main !== undefined) {
        src = {
          code: key,
          kind: main.kind,
          get table(): DecodedTable {
            return main.table;
          },
          outputs,
        };
      }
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

// ---- Colours & type ----

interface Palette {
  readonly bg: string;
  readonly grid: string;
  readonly line: string;
  readonly lineStrong: string;
  readonly strong: string;
  readonly text: string;
  readonly muted: string;
  readonly faint: string;
  readonly ghost: string;
  readonly up: string;
  readonly down: string;
  readonly upFill: string;
  readonly downFill: string;
  readonly accent: string;
  readonly accentDim: string;
  readonly surface2: string;
  readonly surface3: string;
  readonly heat: readonly string[];
  readonly series: readonly string[];
  readonly micro: string;
  readonly microStrong: string;
  readonly figure: string;
}

function palette(): Palette {
  const ui = readToken("--font-ui");
  const micro = readToken("--fs-micro") || "10px";
  return {
    bg: readToken("--bg"),
    grid: readToken("--line-soft"),
    line: readToken("--line"),
    lineStrong: readToken("--line-strong"),
    strong: readToken("--text-strong"),
    text: readToken("--text"),
    muted: readToken("--text-muted"),
    faint: readToken("--text-faint"),
    ghost: readToken("--text-ghost"),
    up: readToken("--up"),
    down: readToken("--down"),
    upFill: readToken("--up-fill-strong"),
    downFill: readToken("--down-fill-strong"),
    accent: readToken("--accent"),
    accentDim: readToken("--accent-dim"),
    surface2: readToken("--surface-2"),
    surface3: readToken("--surface-3"),
    heat: (["--heat-n3", "--heat-n2", "--heat-n1", "--heat-0", "--heat-p1", "--heat-p2", "--heat-p3"] as const).map((t) => readToken(t)),
    series: (["--series-1", "--series-2", "--series-3", "--series-4", "--series-5", "--series-6", "--series-7", "--series-8"] as const).map((t) => readToken(t)),
    micro: `400 ${micro} ${ui}`,
    microStrong: `500 ${micro} ${ui}`,
    figure: `300 ${readToken("--fs-h3") || "18px"} ${readToken("--font-display")}`,
  };
}

// ---- Data helpers ----

type Ctx = CanvasRenderingContext2D;
interface Box {
  readonly x: number;
  readonly y: number;
  readonly w: number;
  readonly h: number;
}

const nums = (c: DecodedColumn | undefined): number[] => (c === undefined ? [] : c.values.map((v) => (typeof v === "number" ? v : Number.NaN)));
const strs = (c: DecodedColumn | undefined): string[] => (c === undefined ? [] : c.values.map((v) => (v === null || v === undefined ? "" : String(v))));
const numeric = (t: DecodedTable): DecodedColumn[] => t.columns.filter((c) => c.numeric);
const finite = (xs: readonly number[]): number[] => xs.filter((v) => Number.isFinite(v));
const col = (t: DecodedTable | undefined, name: string): DecodedColumn | undefined => t?.columns.find((c) => c.name === name);
const out = (s: ThumbSource, id: string): DecodedTable | undefined => s.outputs.find((o) => o.id === id)?.table;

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

/** Pads a range by `f` of its span on both sides. */
function pad([lo, hi]: [number, number], f = 0.06): [number, number] {
  const s = (hi - lo) * f;
  return [lo - s, hi + s];
}

/** Heat step 0…6 (−3…+3) for a standardised value. */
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
/** Crisp 1px hairline coordinate. */
const hl = (v: number): number => Math.round(v) + 0.5;

/** A "nice" tick step for a span (1, 2, 2.5 or 5 × 10^k). */
function niceStep(span: number, target: number): number {
  const raw = span / Math.max(1, target);
  const mag = 10 ** Math.floor(Math.log10(raw));
  const n = raw / mag;
  return (n <= 1 ? 1 : n <= 2 ? 2 : n <= 2.5 ? 2.5 : n <= 5 ? 5 : 10) * mag;
}

function ticks(lo: number, hi: number, target = 4): number[] {
  const step = niceStep(hi - lo, target);
  const out: number[] = [];
  for (let v = Math.ceil(lo / step) * step; v <= hi + step * 1e-9; v += step) out.push(Math.abs(v) < step * 1e-9 ? 0 : v);
  return out;
}

const MINUS = "−";
function fmt(v: number, dp = 0, suffix = ""): string {
  if (!Number.isFinite(v)) return "—";
  const s = Math.abs(v).toFixed(dp);
  return `${v < 0 && Number(s) !== 0 ? MINUS : ""}${s}${suffix}`;
}
const pct = (v: number, dp = 0): string => fmt(v * 100, dp, "%");

// ---- Drawing helpers ----

function textW(ctx: Ctx, t: string): number {
  const m = ctx.measureText(t) as TextMetrics | undefined;
  const w = m?.width;
  return typeof w === "number" && Number.isFinite(w) ? w : t.length * 5.6;
}

function text(ctx: Ctx, t: string, x: number, y: number, colour: string, align: CanvasTextAlign = "left", font?: string): void {
  if (font !== undefined) ctx.font = font;
  ctx.fillStyle = colour;
  ctx.textAlign = align;
  ctx.fillText(t, r1(x), r1(y));
}

/** Pane eyebrow (micro, uppercase, faint) at the pane's top-left. */
function eyebrow(ctx: Ctx, p: Palette, b: Box, label: string): void {
  text(ctx, label.toUpperCase(), b.x, b.y + 5, p.faint, "left", p.microStrong);
}

interface LegendItem {
  readonly label: string;
  readonly colour: string;
  readonly mark: "line" | "box" | "dot" | "dash";
}

/** Right-aligned legend on one line ending at `right`. */
function legend(ctx: Ctx, p: Palette, right: number, y: number, items: readonly LegendItem[]): void {
  ctx.font = p.micro;
  let x = right;
  for (let i = items.length - 1; i >= 0; i -= 1) {
    const it = items[i];
    if (it === undefined) continue;
    const w = textW(ctx, it.label);
    text(ctx, it.label, x, y, p.muted, "right");
    x -= w + 4;
    ctx.fillStyle = it.colour;
    ctx.strokeStyle = it.colour;
    if (it.mark === "box") ctx.fillRect(r1(x - 6), r1(y - 3), 6, 6);
    else if (it.mark === "dot") {
      ctx.beginPath();
      ctx.arc(r1(x - 3), r1(y), 2.5, 0, Math.PI * 2);
      ctx.fill();
    } else {
      ctx.lineWidth = 1.5;
      ctx.setLineDash(it.mark === "dash" ? [2, 2] : []);
      ctx.beginPath();
      ctx.moveTo(r1(x - 10), r1(y));
      ctx.lineTo(r1(x), r1(y));
      ctx.stroke();
      ctx.setLineDash([]);
      x -= 4;
    }
    x -= 14;
  }
}

function hLine(ctx: Ctx, colour: string, x0: number, x1: number, y: number, dash: readonly number[] = []): void {
  ctx.strokeStyle = colour;
  ctx.lineWidth = 1;
  ctx.setLineDash(dash as number[]);
  ctx.beginPath();
  ctx.moveTo(r1(x0), hl(y));
  ctx.lineTo(r1(x1), hl(y));
  ctx.stroke();
  ctx.setLineDash([]);
}

function vLine(ctx: Ctx, colour: string, x: number, y0: number, y1: number): void {
  ctx.strokeStyle = colour;
  ctx.lineWidth = 1;
  ctx.beginPath();
  ctx.moveTo(hl(x), r1(y0));
  ctx.lineTo(hl(x), r1(y1));
  ctx.stroke();
}

/** Polyline through finite points (gaps break the pen). */
function polyline(ctx: Ctx, xs: readonly number[], ys: readonly number[], colour: string, width = 1.25, dash: readonly number[] = []): void {
  ctx.strokeStyle = colour;
  ctx.lineWidth = width;
  ctx.lineJoin = "round";
  ctx.setLineDash(dash as number[]);
  ctx.beginPath();
  let pen = false;
  for (let i = 0; i < xs.length; i += 1) {
    const x = xs[i] ?? Number.NaN;
    const y = ys[i] ?? Number.NaN;
    if (!Number.isFinite(x) || !Number.isFinite(y)) {
      pen = false;
      continue;
    }
    if (pen) ctx.lineTo(r1(x), r1(y));
    else ctx.moveTo(r1(x), r1(y));
    pen = true;
  }
  ctx.stroke();
  ctx.setLineDash([]);
}

/** Filled band between two series (alpha fill; the only "area" use, canvas-only per DESIGN). */
function band(ctx: Ctx, xs: readonly number[], hi: readonly number[], lo: readonly number[], colour: string, alpha: number): void {
  const idx = xs.map((_, i) => i).filter((i) => Number.isFinite(hi[i] ?? Number.NaN) && Number.isFinite(lo[i] ?? Number.NaN));
  if (idx.length < 2) return;
  ctx.globalAlpha = alpha;
  ctx.fillStyle = colour;
  ctx.beginPath();
  idx.forEach((i, k) => (k === 0 ? ctx.moveTo(r1(xs[i] ?? 0), r1(hi[i] ?? 0)) : ctx.lineTo(r1(xs[i] ?? 0), r1(hi[i] ?? 0))));
  for (let k = idx.length - 1; k >= 0; k -= 1) {
    const i = idx[k] ?? 0;
    ctx.lineTo(r1(xs[i] ?? 0), r1(lo[i] ?? 0));
  }
  ctx.closePath();
  ctx.fill();
  ctx.globalAlpha = 1;
}

/** Right-hand value axis: tick labels in the gutter, hairline grid across the plot. */
function yAxis(ctx: Ctx, p: Palette, plot: Box, lo: number, hi: number, label: (v: number) => string, target = 3, grid = true): (v: number) => number {
  const sy = (v: number): number => plot.y + plot.h - ((v - lo) / (hi - lo || 1)) * plot.h;
  ctx.font = p.micro;
  for (const t of ticks(lo, hi, target)) {
    const y = sy(t);
    if (y < plot.y - 0.5 || y > plot.y + plot.h + 0.5) continue;
    if (grid) hLine(ctx, p.grid, plot.x, plot.x + plot.w, y);
    text(ctx, label(t), plot.x + plot.w + 4, y, p.faint, "left");
  }
  return sy;
}

/** Last-value tag in the right gutter. */
function lastTag(ctx: Ctx, p: Palette, plot: Box, y: number, label: string, fill: string): void {
  ctx.font = p.microStrong;
  const w = textW(ctx, label) + 6;
  ctx.fillStyle = fill;
  ctx.fillRect(r1(plot.x + plot.w + 2), r1(y - 6), r1(w), 12);
  text(ctx, label, plot.x + plot.w + 5, y + 0.5, p.bg, "left");
}

/** Evenly downsamples to at most `n` indices (keeps the last one). */
function sampleIdx(len: number, n: number): number[] {
  if (len <= n) return Array.from({ length: len }, (_, i) => i);
  const out: number[] = [];
  for (let k = 0; k < n; k += 1) out.push(Math.round((k * (len - 1)) / (n - 1)));
  return out;
}

const shortSector = (s: string): string => s.replace(/^Sector\s+/i, "");

// ---- Painters ----

type Painter = (ctx: Ctx, s: ThumbSource, p: Palette, box: Box) => boolean;

/** .FSCORE — the "Final score" table with heat-coloured sub-scores, plus the top score and the score distribution. */
const fscore: Painter = (ctx, s, p, b) => {
  const t = out(s, "final");
  const ranks = nums(col(t, "rank"));
  const tickers = strs(col(t, "ticker") ?? col(t, "security"));
  const sectors = strs(col(t, "sector"));
  const scoreCols = ["final", "value", "quality", "momentum", "growth"].map((n) => nums(col(t, n)));
  if (t === undefined || t.rows === 0 || scoreCols[0]?.length === 0) return false;
  const tableW = Math.round(b.w * 0.68);
  const tb: Box = { x: b.x, y: b.y, w: tableW, h: b.h };
  eyebrow(ctx, p, tb, "Final score");
  legend(ctx, p, tb.x + tb.w, b.y + 5, [
    { label: "low", colour: p.heat[1] ?? p.down, mark: "box" },
    { label: "high", colour: p.heat[6] ?? p.up, mark: "box" },
  ]);
  const heads = ["#", "TICKER", "SECTOR", "FINAL", "VAL", "QUAL", "MOM", "GRO"];
  const fixed = [16, 44, 40];
  const cellW = (tb.w - fixed.reduce((a, v) => a + v, 0) - 6) / 5;
  const xs: number[] = [];
  let cx = tb.x;
  for (const w of fixed) {
    xs.push(cx);
    cx += w;
  }
  cx += 6;
  for (let k = 0; k < 5; k += 1) xs.push(cx + k * cellW);
  const headY = b.y + 22;
  ctx.font = p.microStrong;
  heads.forEach((h, k) => {
    const x = xs[k] ?? tb.x;
    if (k === 0) text(ctx, h, x + 12, headY, p.faint, "right");
    else if (k < 3) text(ctx, h, x + 4, headY, p.faint, "left");
    else text(ctx, h, x + cellW / 2, headY, p.faint, "center");
  });
  hLine(ctx, p.line, tb.x, tb.x + tb.w, headY + 7);
  const rowH = 15;
  const top = headY + 8;
  const n = Math.min(t.rows, Math.floor((b.y + b.h - top) / rowH));
  for (let i = 0; i < n; i += 1) {
    const y = top + i * rowH;
    const mid = y + rowH / 2;
    if (i === 0) {
      ctx.fillStyle = p.accentDim;
      ctx.fillRect(tb.x, y, tb.w, rowH - 1);
      ctx.fillStyle = p.accent;
      ctx.fillRect(tb.x, y, 1, rowH - 1);
    }
    ctx.font = p.micro;
    text(ctx, fmt(ranks[i] ?? i + 1), (xs[0] ?? 0) + 12, mid, p.faint, "right");
    text(ctx, tickers[i] ?? "", (xs[1] ?? 0) + 4, mid, i === 0 ? p.strong : p.text, "left", p.microStrong);
    text(ctx, shortSector(sectors[i] ?? ""), (xs[2] ?? 0) + 4, mid, p.muted, "left", p.micro);
    for (let k = 0; k < 5; k += 1) {
      const v = scoreCols[k]?.[i] ?? Number.NaN;
      const x = xs[3 + k] ?? 0;
      ctx.fillStyle = p.heat[heatIndex((v - 50) / 16)] ?? p.surface3;
      ctx.fillRect(r1(x + 1), r1(y + 1), r1(cellW - 2), rowH - 3);
      text(ctx, fmt(v, k === 0 ? 1 : 0), x + cellW / 2, mid, k === 0 ? p.strong : p.text, "center", k === 0 ? p.microStrong : p.micro);
    }
    hLine(ctx, p.grid, tb.x, tb.x + tb.w, y + rowH - 1);
  }
  // Right pane: top score figure + score distribution with the top security's bin highlighted.
  const rb: Box = { x: b.x + tableW + 14, y: b.y, w: b.w - tableW - 14, h: b.h };
  eyebrow(ctx, p, rb, "Top score");
  const best = scoreCols[0]?.[0] ?? Number.NaN;
  text(ctx, fmt(best, 1), rb.x, rb.y + 30, p.strong, "left", p.figure);
  text(ctx, `${tickers[0] ?? ""} · ${sectors[0] ?? ""}`, rb.x, rb.y + 48, p.muted, "left", p.micro);
  const dist = out(s, "dist");
  const counts = nums(col(dist, "securities") ?? (dist !== undefined ? numeric(dist)[0] : undefined));
  const cats = strs(col(dist, "category"));
  const hb: Box = { x: rb.x, y: rb.y + 76, w: rb.w, h: rb.h - 76 - 14 };
  eyebrow(ctx, p, { ...hb, y: hb.y - 12 }, "Distribution");
  hLine(ctx, p.line, hb.x, hb.x + hb.w, hb.y + hb.h);
  if (counts.length > 0) {
    const [, cMax] = extent(counts);
    const bw = hb.w / counts.length;
    counts.forEach((c, k) => {
      const lo = Number.parseFloat(cats[k] ?? "");
      const hit = Number.isFinite(lo) && best >= lo && best < lo + 100 / counts.length;
      const hgt = Math.max(c > 0 ? 1 : 0, (c / (cMax || 1)) * (hb.h - 4));
      ctx.fillStyle = hit ? p.accent : p.lineStrong;
      ctx.fillRect(r1(hb.x + k * bw + 0.5), r1(hb.y + hb.h - hgt), r1(Math.max(1, bw - 1.5)), r1(hgt));
    });
  }
  ctx.font = p.micro;
  text(ctx, "0", hb.x, hb.y + hb.h + 8, p.faint, "left");
  text(ctx, "50", hb.x + hb.w / 2, hb.y + hb.h + 8, p.faint, "center");
  text(ctx, "100", hb.x + hb.w, hb.y + hb.h + 8, p.faint, "right");
  return true;
};

/** .OSCBT — return densities across securities (total / max / min) over the strategy equity curve. */
const oscbt: Painter = (ctx, s, p, b) => {
  const kde = out(s, "kde");
  const x = nums(col(kde, "x"));
  const series = [
    { name: "Total", ys: nums(col(kde, "total")), c: p.series[0] ?? p.accent },
    { name: "Max", ys: nums(col(kde, "max")), c: p.series[1] ?? p.text },
    { name: "Min", ys: nums(col(kde, "min")), c: p.series[2] ?? p.muted },
  ].filter((q) => finite(q.ys).length > 1);
  if (x.length < 2 || series.length === 0) return false;
  const gutter = 30;
  const top: Box = { x: b.x, y: b.y, w: b.w, h: Math.round(b.h * 0.58) };
  eyebrow(ctx, p, top, "Return density");
  legend(ctx, p, b.x + b.w, b.y + 5, series.map((q) => ({ label: q.name, colour: q.c, mark: "line" as const })));
  const plot: Box = { x: top.x, y: top.y + 16, w: top.w - gutter, h: top.h - 32 };
  const [x0, x1] = extent(x);
  const [, yMax] = extent(series.flatMap((q) => q.ys));
  const sx = (v: number): number => plot.x + ((v - x0) / (x1 - x0)) * plot.w;
  const sy = (v: number): number => plot.y + plot.h - (v / (yMax * 1.08 || 1)) * plot.h;
  for (const t of ticks(x0, x1, 5)) {
    const px = sx(t);
    vLine(ctx, t === 0 ? p.line : p.grid, px, plot.y, plot.y + plot.h);
    text(ctx, pct(t), px, plot.y + plot.h + 8, p.faint, "center", p.micro);
  }
  hLine(ctx, p.line, plot.x, plot.x + plot.w, plot.y + plot.h);
  const px = x.map(sx);
  series.forEach((q, k) => {
    const py = q.ys.map(sy);
    if (k === 0) band(ctx, px, py, px.map(() => plot.y + plot.h), q.c, 0.16);
    polyline(ctx, px, py, q.c, 1.5);
  });
  // Equity curve vs benchmark.
  const eq = out(s, "equity_curve");
  const e = nums(col(eq, "equity"));
  const bm = nums(col(eq, "benchmark"));
  const bot: Box = { x: b.x, y: top.y + top.h + 8, w: b.w, h: b.h - top.h - 8 };
  if (e.length > 1) {
    eyebrow(ctx, p, bot, "Equity vs benchmark");
    legend(ctx, p, b.x + b.w, bot.y + 5, [
      { label: "Strategy", colour: p.series[0] ?? p.accent, mark: "line" },
      { label: "Benchmark", colour: p.muted, mark: "line" },
    ]);
    const ep: Box = { x: bot.x, y: bot.y + 14, w: bot.w - gutter, h: bot.h - 16 };
    const [lo, hi] = pad(extent([...e, ...bm]));
    const syE = yAxis(ctx, p, ep, lo, hi, (v) => fmt(v), 2);
    const idx = sampleIdx(e.length, 160);
    const ex = idx.map((i) => ep.x + (i / (e.length - 1)) * ep.w);
    polyline(ctx, ex, idx.map((i) => syE(bm[i] ?? Number.NaN)), p.muted, 1);
    polyline(ctx, ex, idx.map((i) => syE(e[i] ?? Number.NaN)), p.series[0] ?? p.accent, 1.5);
    const last = e[e.length - 1] ?? Number.NaN;
    if (Number.isFinite(last)) lastTag(ctx, p, ep, syE(last), fmt(last), p.series[0] ?? p.accent);
  }
  return true;
};

/** .BONDRV — the pairwise z-score matrix beside the selected pair's spread and z history. */
const bondrv: Painter = (ctx, s, p, b) => {
  const zm = out(s, "zmatrix");
  if (zm === undefined || zm.rows === 0) return false;
  const labels = strs(col(zm, "bond") ?? zm.columns.find((c) => !c.numeric));
  const cols = numeric(zm).slice(0, 16);
  if (cols.length === 0) return false;
  const short = (l: string): string => {
    const m = /(\d+(?:\.\d+)?)\s+(\d{4})/.exec(l);
    return m === null ? l.slice(0, 8) : `${m[1] ?? ""} ’${(m[2] ?? "").slice(2)}`;
  };
  const labelW = 46;
  const n = Math.min(zm.rows, cols.length);
  const side = Math.min(b.h - 18, b.w * 0.56 - labelW);
  const cell = side / n;
  const mx = b.x + labelW;
  const my = b.y + 16;
  eyebrow(ctx, p, b, "Pairwise z-score");
  for (let i = 0; i < n; i += 1) {
    text(ctx, short(labels[i] ?? ""), mx - 5, my + i * cell + cell / 2, p.muted, "right", p.micro);
    for (let j = 0; j < n; j += 1) {
      const v = nums(cols[j])[i] ?? Number.NaN;
      ctx.fillStyle = i === j || !Number.isFinite(v) ? p.surface2 : (p.heat[heatIndex(v)] ?? p.surface3);
      ctx.fillRect(r1(mx + j * cell), r1(my + i * cell), r1(cell - 1), r1(cell - 1));
      if (Math.abs(v) >= 2 && cell >= 24) text(ctx, fmt(v, 1), mx + j * cell + cell / 2, my + i * cell + cell / 2 + 0.5, p.strong, "center", p.micro);
    }
  }
  const rx = mx + side + 18;
  const gutter = 28;
  const rw = b.x + b.w - rx;
  const spread = out(s, "pair_spread");
  const a = nums(col(spread, "a"));
  const bb = nums(col(spread, "b"));
  const zt = nums(col(out(s, "pair_z"), "z"));
  const half = (b.h - 8) / 2;
  const sp: Box = { x: rx, y: b.y, w: rw, h: half };
  eyebrow(ctx, p, sp, "Pair spread, bp");
  legend(ctx, p, b.x + b.w, b.y + 5, [
    { label: "A", colour: p.series[0] ?? p.accent, mark: "line" },
    { label: "B", colour: p.series[2] ?? p.muted, mark: "line" },
  ]);
  const span = 260;
  const from = Math.max(0, a.length - span);
  if (a.length > 1) {
    const plot: Box = { x: sp.x, y: sp.y + 16, w: sp.w - gutter, h: sp.h - 18 };
    const sl = (xs: number[]): number[] => xs.slice(from);
    const [lo, hi] = pad(extent([...sl(a), ...sl(bb)]));
    const sy = yAxis(ctx, p, plot, lo, hi, (v) => fmt(v), 2);
    const idx = sampleIdx(a.length - from, 130);
    const px = idx.map((i) => plot.x + (i / (a.length - from - 1)) * plot.w);
    polyline(ctx, px, idx.map((i) => sy(bb[from + i] ?? Number.NaN)), p.series[2] ?? p.muted, 1.25);
    polyline(ctx, px, idx.map((i) => sy(a[from + i] ?? Number.NaN)), p.series[0] ?? p.accent, 1.25);
  }
  const zp: Box = { x: rx, y: b.y + half + 8, w: rw, h: half };
  eyebrow(ctx, p, zp, "Pair z-score");
  if (zt.length > 1) {
    const plot: Box = { x: zp.x, y: zp.y + 16, w: zp.w - gutter, h: zp.h - 18 };
    const zs = zt.slice(Math.max(0, zt.length - span));
    const lim = Math.max(3, ...finite(zs).map((v) => Math.abs(v)));
    const sy = (v: number): number => plot.y + plot.h / 2 - (v / lim) * (plot.h / 2);
    for (const g of [-2, 2]) {
      hLine(ctx, g > 0 ? p.down : p.up, plot.x, plot.x + plot.w, sy(g), [2, 3]);
      text(ctx, fmt(g, 0), plot.x + plot.w + 4, sy(g), p.faint, "left", p.micro);
    }
    hLine(ctx, p.line, plot.x, plot.x + plot.w, sy(0));
    text(ctx, "0", plot.x + plot.w + 4, sy(0), p.faint, "left", p.micro);
    const idx = sampleIdx(zs.length, 130);
    polyline(ctx, idx.map((i) => plot.x + (i / (zs.length - 1)) * plot.w), idx.map((i) => sy(zs[i] ?? Number.NaN)), p.series[3] ?? p.accent, 1.25);
  }
  return true;
};

/** .EQRV — members' valuation z-scores (vs sector bars, vs own-history dots) and the metric history band. */
const eqrv: Painter = (ctx, s, p, b) => {
  const m = out(s, "members");
  const zs = nums(col(m, "z_sector"));
  const zo = nums(col(m, "z_own"));
  if (m === undefined || finite(zs).length === 0) return false;
  const lw = Math.round(b.w * 0.6);
  const lb: Box = { x: b.x, y: b.y, w: lw, h: b.h };
  eyebrow(ctx, p, lb, "Valuation z-score");
  legend(ctx, p, lb.x + lb.w, b.y + 5, [
    { label: "vs sector", colour: p.up, mark: "box" },
    { label: "vs own history", colour: p.accent, mark: "dot" },
  ]);
  const plot: Box = { x: lb.x + 18, y: lb.y + 16, w: lb.w - 18, h: lb.h - 18 };
  const order = zs.map((v, i) => [v, i] as const).filter(([v]) => Number.isFinite(v)).sort((a, c) => c[0] - a[0] || a[1] - c[1]);
  const lim = Math.max(2.5, ...order.map(([v]) => Math.abs(v)), ...finite(zo).map((v) => Math.abs(v)));
  const mid = plot.y + plot.h / 2;
  const sy = (v: number): number => mid - (v / lim) * (plot.h / 2);
  for (const g of [-2, 2]) {
    hLine(ctx, p.grid, plot.x, plot.x + plot.w, sy(g), [2, 3]);
    text(ctx, g > 0 ? "+2" : `${MINUS}2`, plot.x - 4, sy(g), p.faint, "right", p.micro);
  }
  text(ctx, "0", plot.x - 4, mid, p.faint, "right", p.micro);
  const bw = plot.w / Math.max(1, order.length);
  order.forEach(([v], k) => {
    ctx.fillStyle = v >= 0 ? p.up : p.down;
    const top = Math.min(sy(v), mid);
    ctx.fillRect(r1(plot.x + k * bw + bw * 0.14), r1(top), r1(Math.max(1, bw * 0.72)), r1(Math.max(1, Math.abs(sy(v) - mid))));
  });
  ctx.fillStyle = p.accent;
  order.forEach(([, i], k) => {
    const v = zo[i];
    if (v === undefined || !Number.isFinite(v)) return;
    ctx.beginPath();
    ctx.arc(r1(plot.x + k * bw + bw / 2), r1(sy(v)), 1.6, 0, Math.PI * 2);
    ctx.fill();
  });
  hLine(ctx, p.line, plot.x, plot.x + plot.w, mid);
  // Metric history of the first member: own mean ± band, sector median, the metric itself.
  const hst = out(s, "history");
  const metric = nums(col(hst, "metric"));
  const rb: Box = { x: b.x + lw + 16, y: b.y, w: b.w - lw - 16, h: b.h };
  eyebrow(ctx, p, rb, "Metric history · ±1σ");
  if (metric.length > 1) {
    const up = nums(col(hst, "upper"));
    const lo = nums(col(hst, "lower"));
    const mean = nums(col(hst, "own_mean"));
    const sect = nums(col(hst, "sector_median"));
    const plot2: Box = { x: rb.x, y: rb.y + 16, w: rb.w - 28, h: rb.h - 30 };
    const [y0, y1] = pad(extent([...metric, ...up, ...lo, ...sect]));
    const sy2 = yAxis(ctx, p, plot2, y0, y1, (v) => fmt(v, 0), 3);
    const px = metric.map((_, i) => plot2.x + (i / (metric.length - 1)) * plot2.w);
    band(ctx, px, up.map(sy2), lo.map(sy2), p.accent, 0.12);
    polyline(ctx, px, mean.map(sy2), p.faint, 1, [3, 3]);
    polyline(ctx, px, sect.map(sy2), p.series[2] ?? p.muted, 1.25);
    polyline(ctx, px, metric.map(sy2), p.series[1] ?? p.text, 1.5);
    const last = metric[metric.length - 1] ?? Number.NaN;
    if (Number.isFinite(last)) lastTag(ctx, p, plot2, sy2(last), fmt(last, 1), p.series[1] ?? p.text);
    hLine(ctx, p.line, plot2.x, plot2.x + plot2.w, plot2.y + plot2.h);
    ctx.font = p.micro;
    text(ctx, "5Y", plot2.x, plot2.y + plot2.h + 8, p.faint, "left");
    text(ctx, "now", plot2.x + plot2.w, plot2.y + plot2.h + 8, p.faint, "right");
  }
  return true;
};

/** Heat colour for t ∈ [−1, 1] painted as heat-0 overlaid by the end colour at |t| (no colour parsing). */
function heatFill(ctx: Ctx, p: Palette, t: number, draw: () => void): void {
  ctx.globalAlpha = 1;
  ctx.fillStyle = p.heat[3] ?? p.surface3;
  draw();
  const a = Math.min(1, Math.abs(t));
  if (a > 0) {
    ctx.globalAlpha = Math.round((0.18 + 0.82 * a) * 100) / 100;
    ctx.fillStyle = (t >= 0 ? p.heat[6] : p.heat[0]) ?? p.accent;
    draw();
    ctx.globalAlpha = 1;
  }
}

/** .ECODASH — the latest-value choropleth with its scale bar and the selected country's history. */
const ecodash: Painter = (ctx, s, p, b) => {
  const map = out(s, "map");
  const isoCol = col(map, "iso3") ?? map?.columns.find((c) => !c.numeric);
  const vals = nums(col(map, "value") ?? (map !== undefined ? numeric(map)[0] : undefined));
  if (map === undefined || isoCol === undefined || vals.length === 0) return false;
  const fv = finite(vals).sort((a, c) => a - c);
  const [vMin, vMax] = extent(fv);
  const diverging = vMin < 0 && vMax > 0;
  // Robust domain (as in the app's renderer): the 90th percentile of |v| caps a diverging ramp; a
  // sequential ramp is quantile-based so a few extreme prints do not flatten every other country.
  const absSorted = fv.map((v) => Math.abs(v)).sort((a, c) => a - c);
  const spread = absSorted[Math.round((absSorted.length - 1) * 0.9)] || 1;
  const rank = (v: number): number => {
    if (fv.length < 2) return 0.5;
    let k = 0;
    while (k < fv.length && (fv[k] ?? 0) < v) k += 1;
    return k / (fv.length - 1);
  };
  const tOf = (v: number): number => (diverging ? Math.max(-1, Math.min(1, v / spread)) : rank(v));
  const level = new Map<string, number>();
  strs(isoCol).forEach((iso, i) => {
    const v = vals[i] ?? Number.NaN;
    if (iso !== "" && Number.isFinite(v)) level.set(iso, tOf(v));
  });
  const title = s.outputs.find((o) => o.id === "map")?.title ?? "Latest value";
  eyebrow(ctx, p, b, title);
  const strip = 30;
  const mb: Box = { x: b.x, y: b.y + 12, w: b.w, h: b.h - 12 - strip };
  const lonSpan = OUTLINE_BOUNDS.maxLon - OUTLINE_BOUNDS.minLon;
  const latSpan = OUTLINE_BOUNDS.maxLat - OUTLINE_BOUNDS.minLat;
  const scale = Math.min(mb.w / lonSpan, mb.h / latSpan);
  const ox = mb.x + (mb.w - lonSpan * scale) / 2;
  const oy = mb.y + (mb.h - latSpan * scale) / 2;
  ctx.lineJoin = "round";
  for (const shape of worldOutline()) {
    const t = level.get(shape.iso3);
    const trace = (): void => {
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
      ctx.fill("evenodd");
    };
    if (t === undefined) {
      ctx.fillStyle = p.surface2;
      trace();
    } else heatFill(ctx, p, diverging ? t : 0.08 + 0.92 * t, trace);
    ctx.globalAlpha = 1;
    ctx.strokeStyle = t === undefined ? p.grid : p.line;
    ctx.lineWidth = 0.5;
    ctx.stroke();
  }
  ctx.globalAlpha = 1;
  // Scale bar (bottom-left) and the selected country's history (bottom-right).
  const sbY = b.y + b.h - 14;
  const sbW = Math.min(150, b.w * 0.34);
  const steps = 24;
  for (let k = 0; k < steps; k += 1) {
    const u = k / (steps - 1);
    const t = diverging ? u * 2 - 1 : 0.08 + 0.92 * u;
    heatFill(ctx, p, t, () => ctx.fillRect(r1(b.x + (k * sbW) / steps), r1(sbY - 4), r1(sbW / steps + 0.4), 6));
  }
  ctx.font = p.micro;
  const median = fv[Math.floor((fv.length - 1) / 2)] ?? 0;
  text(ctx, diverging ? `≤${fmt(-spread, 1, "%")}` : fmt(vMin, 1, "%"), b.x, sbY + 9, p.faint, "left");
  text(ctx, diverging ? "0" : fmt(median, 1, "%"), b.x + sbW / 2, sbY + 9, p.faint, "center");
  text(ctx, diverging ? `≥${fmt(spread, 1, "%")}` : fmt(vMax, 1, "%"), b.x + sbW, sbY + 9, p.faint, "right");
  const ser = out(s, "series");
  const v = nums(col(ser, "value"));
  const med = nums(col(ser, "median"));
  if (v.length > 1) {
    const w = Math.min(190, b.w * 0.4);
    const plot: Box = { x: b.x + b.w - w, y: b.y + b.h - strip + 4, w, h: strip - 6 };
    const [lo, hi] = pad(extent([...v, ...med]));
    const sy = (u: number): number => plot.y + plot.h - ((u - lo) / (hi - lo || 1)) * plot.h;
    const px = v.map((_, i) => plot.x + (i / (v.length - 1)) * plot.w);
    text(ctx, "HISTORY", plot.x - 8, plot.y + plot.h / 2, p.faint, "right", p.microStrong);
    hLine(ctx, p.grid, plot.x, plot.x + plot.w, plot.y + plot.h);
    polyline(ctx, px, med.map(sy), p.faint, 1, [2, 2]);
    polyline(ctx, px, v.map(sy), p.series[0] ?? p.accent, 1.25);
  }
  return true;
};

/** .TECHA — candles with moving averages and Bollinger band, volume, RSI and MACD panes. */
const techa: Painter = (ctx, s, p, b) => {
  const t = out(s, "chart") ?? s.table;
  const all = {
    o: nums(col(t, "open")),
    h: nums(col(t, "high")),
    l: nums(col(t, "low")),
    c: nums(col(t, "close")),
    v: nums(col(t, "volume")),
    f: nums(col(t, "sma_fast")),
    sl: nums(col(t, "sma_slow")),
    bu: nums(col(t, "bb_upper")),
    bl: nums(col(t, "bb_lower")),
    rsi: nums(col(t, "rsi")),
    macd: nums(col(t, "macd")),
    sig: nums(col(t, "macd_signal")),
    hist: nums(col(t, "macd_hist")),
  };
  if (all.c.length < 10) return false;
  const n = Math.min(all.c.length, 96);
  const from = all.c.length - n;
  const sl = (xs: number[]): number[] => xs.slice(from);
  const d = Object.fromEntries(Object.entries(all).map(([k, xs]) => [k, sl(xs)])) as typeof all;
  const gutter = 32;
  const pw = b.w - gutter;
  const priceH = Math.round(b.h * 0.58);
  const price: Box = { x: b.x, y: b.y + 14, w: pw, h: priceH - 14 };
  eyebrow(ctx, p, b, "Price and indicators");
  const fast = p.series[0] ?? p.accent;
  const slow = p.series[2] ?? p.muted;
  legend(ctx, p, b.x + b.w, b.y + 5, [
    { label: "SMA fast", colour: fast, mark: "line" },
    { label: "SMA slow", colour: slow, mark: "line" },
    { label: "Bollinger", colour: p.faint, mark: "dash" },
  ]);
  const step = pw / n;
  const xAt = (i: number): number => price.x + i * step + step / 2;
  const xs = d.c.map((_, i) => xAt(i));
  const [lo, hi] = pad(extent([...d.l, ...d.h, ...finite(d.bu), ...finite(d.bl)]), 0.04);
  const sy = yAxis(ctx, p, price, lo, hi, (v) => fmt(v, 0), 4);
  // Volume (bottom 22% of the price pane).
  const [, vMax] = extent(d.v);
  const vh = price.h * 0.22;
  for (let i = 0; i < n; i += 1) {
    const up = (d.c[i] ?? 0) >= (d.o[i] ?? 0);
    const hgt = ((d.v[i] ?? 0) / (vMax || 1)) * vh;
    ctx.fillStyle = up ? p.upFill : p.downFill;
    ctx.fillRect(r1(price.x + i * step + step * 0.15), r1(price.y + price.h - hgt), r1(Math.max(1, step * 0.7)), r1(hgt));
  }
  band(ctx, xs, d.bu.map(sy), d.bl.map(sy), p.accent, 0.07);
  polyline(ctx, xs, d.bu.map(sy), p.faint, 1, [2, 2]);
  polyline(ctx, xs, d.bl.map(sy), p.faint, 1, [2, 2]);
  for (let i = 0; i < n; i += 1) {
    const cv = d.c[i] ?? Number.NaN;
    const ov = d.o[i] ?? cv;
    if (!Number.isFinite(cv) || !Number.isFinite(ov)) continue;
    ctx.fillStyle = cv >= ov ? p.up : p.down;
    const x = price.x + i * step;
    const hiY = sy(d.h[i] ?? Math.max(cv, ov));
    const loY = sy(d.l[i] ?? Math.min(cv, ov));
    ctx.fillRect(r1(x + step / 2 - 0.5), r1(hiY), 1, r1(Math.max(1, loY - hiY)));
    const top = sy(Math.max(cv, ov));
    ctx.fillRect(r1(x + step * 0.16), r1(top), r1(Math.max(1, step * 0.68)), r1(Math.max(1, sy(Math.min(cv, ov)) - top)));
  }
  polyline(ctx, xs, d.sl.map(sy), slow, 1.25);
  polyline(ctx, xs, d.f.map(sy), fast, 1.25);
  const last = d.c[n - 1] ?? Number.NaN;
  const prev = d.c[n - 2] ?? last;
  if (Number.isFinite(last)) lastTag(ctx, p, price, sy(last), fmt(last, 2), last >= prev ? p.up : p.down);
  // RSI pane.
  const rsiBox: Box = { x: b.x, y: b.y + priceH + 6, w: pw, h: Math.round(b.h * 0.19) };
  const ry = (v: number): number => rsiBox.y + rsiBox.h - (v / 100) * rsiBox.h;
  hLine(ctx, p.line, rsiBox.x, rsiBox.x + rsiBox.w, rsiBox.y - 3);
  for (const g of [30, 70]) {
    hLine(ctx, p.grid, rsiBox.x, rsiBox.x + rsiBox.w, ry(g), [2, 3]);
    text(ctx, String(g), rsiBox.x + rsiBox.w + 4, ry(g), p.faint, "left", p.micro);
  }
  polyline(ctx, xs, d.rsi.map(ry), p.series[5] ?? p.accent, 1.25);
  text(ctx, "RSI", rsiBox.x + 2, rsiBox.y + 5, p.faint, "left", p.microStrong);
  // MACD pane.
  const mb: Box = { x: b.x, y: rsiBox.y + rsiBox.h + 8, w: pw, h: b.y + b.h - (rsiBox.y + rsiBox.h + 8) };
  hLine(ctx, p.line, mb.x, mb.x + mb.w, mb.y - 3);
  const mLim = Math.max(1e-9, ...finite([...d.macd, ...d.sig, ...d.hist]).map((v) => Math.abs(v)));
  const my = (v: number): number => mb.y + mb.h / 2 - (v / mLim) * (mb.h / 2);
  for (let i = 0; i < n; i += 1) {
    const v = d.hist[i] ?? Number.NaN;
    if (!Number.isFinite(v)) continue;
    ctx.fillStyle = v >= 0 ? p.upFill : p.downFill;
    const top = Math.min(my(v), my(0));
    ctx.fillRect(r1(mb.x + i * step + step * 0.15), r1(top), r1(Math.max(1, step * 0.7)), r1(Math.max(0.5, Math.abs(my(v) - my(0)))));
  }
  polyline(ctx, xs, d.sig.map(my), slow, 1);
  polyline(ctx, xs, d.macd.map(my), fast, 1.25);
  text(ctx, "MACD", mb.x + 2, mb.y + 5, p.faint, "left", p.microStrong);
  text(ctx, "0", mb.x + mb.w + 4, my(0), p.faint, "left", p.micro);
  return true;
};

/**
 * .EARNMON — what the app really shows today: its bubble chart is pending (the app reports "renderer
 * unavailable"), so the miniature is the Reporters table and the median reaction by sector, with a
 * "Chart pending" tag where the bubble chart will go.
 */
const earnmon: Painter = (ctx, s, p, b) => {
  const t = out(s, "reporters");
  const secs = strs(col(t, "security"));
  const sectors = strs(col(t, "sector"));
  const surprise = nums(col(t, "surprise"));
  const reaction = nums(col(t, "reaction"));
  const scores = ["value", "quality", "momentum"].map((n) => nums(col(t, n)));
  if (t === undefined || t.rows === 0 || surprise.length === 0) return false;
  const lw = Math.round(b.w * 0.66);
  const lb: Box = { x: b.x, y: b.y, w: lw, h: b.h };
  eyebrow(ctx, p, lb, "Reporters");
  // "Chart pending" tag (dashed outline) for the bubble chart the app cannot render yet.
  const tag = "Bubble chart pending";
  ctx.font = p.microStrong;
  const tw = textW(ctx, tag) + 10;
  ctx.strokeStyle = p.lineStrong;
  ctx.lineWidth = 1;
  ctx.setLineDash([2, 2]);
  ctx.strokeRect(hl(lb.x + lb.w - tw), hl(lb.y - 1), Math.round(tw - 1), 12);
  ctx.setLineDash([]);
  text(ctx, tag, lb.x + lb.w - tw / 2, lb.y + 5, p.muted, "center");
  const heads = ["SECURITY", "SEC", "SURPR.", "REACT.", "VAL", "QUAL", "MOM"];
  const widths = [62, 18, 46, 46];
  const xs: number[] = [];
  let cx = lb.x;
  for (const w of widths) {
    xs.push(cx);
    cx += w;
  }
  const cellW = (lb.x + lb.w - cx - 4) / 3;
  for (let k = 0; k < 3; k += 1) xs.push(cx + 4 + k * cellW);
  const headY = b.y + 22;
  heads.forEach((h, k) => {
    const x = xs[k] ?? lb.x;
    if (k < 2) text(ctx, h, x + 2, headY, p.faint, "left", p.microStrong);
    else if (k < 4) text(ctx, h, x + (widths[k] ?? 0) - 4, headY, p.faint, "right", p.microStrong);
    else text(ctx, h, x + cellW / 2, headY, p.faint, "center", p.microStrong);
  });
  hLine(ctx, p.line, lb.x, lb.x + lb.w, headY + 7);
  const rowH = 15;
  const top = headY + 8;
  const n = Math.min(t.rows, Math.floor((b.y + b.h - top) / rowH));
  const signed = (v: number): string => (Number.isFinite(v) && v > 0 ? `+${pct(v, 1)}` : pct(v, 1));
  for (let i = 0; i < n; i += 1) {
    const y = top + i * rowH;
    const mid = y + rowH / 2;
    if (i === 0) {
      ctx.fillStyle = p.accentDim;
      ctx.fillRect(lb.x, y, lb.w, rowH - 1);
      ctx.fillStyle = p.accent;
      ctx.fillRect(lb.x, y, 1, rowH - 1);
    }
    text(ctx, secs[i] ?? "", (xs[0] ?? 0) + 2, mid, i === 0 ? p.strong : p.text, "left", p.microStrong);
    text(ctx, shortSector(sectors[i] ?? ""), (xs[1] ?? 0) + 2, mid, p.muted, "left", p.micro);
    const sv = surprise[i] ?? Number.NaN;
    const rv = reaction[i] ?? Number.NaN;
    text(ctx, signed(sv), (xs[2] ?? 0) + (widths[2] ?? 0) - 4, mid, sv >= 0 ? p.up : p.down, "right", p.micro);
    text(ctx, signed(rv), (xs[3] ?? 0) + (widths[3] ?? 0) - 4, mid, rv >= 0 ? p.up : p.down, "right", p.micro);
    for (let k = 0; k < 3; k += 1) {
      const v = scores[k]?.[i] ?? Number.NaN;
      const x = xs[4 + k] ?? 0;
      ctx.fillStyle = p.heat[heatIndex((v - 50) / 16)] ?? p.surface3;
      ctx.fillRect(r1(x + 1), r1(y + 1), r1(cellW - 2), rowH - 3);
      text(ctx, fmt(v), x + cellW / 2, mid, p.text, "center", p.micro);
    }
    hLine(ctx, p.grid, lb.x, lb.x + lb.w, y + rowH - 1);
  }
  // Median reaction by sector (horizontal signed bars).
  const bs = out(s, "by_sector");
  const cats = strs(col(bs, "category"));
  const med = nums(col(bs, "median_reaction") ?? (bs !== undefined ? numeric(bs)[0] : undefined));
  const rb: Box = { x: b.x + lw + 16, y: b.y, w: b.w - lw - 16, h: b.h };
  eyebrow(ctx, p, rb, "Median reaction");
  if (med.length > 0) {
    const lim = Math.max(1e-9, ...finite(med).map((v) => Math.abs(v)));
    const labelW = 16;
    const valW = 38;
    const zx = rb.x + labelW + (rb.w - labelW - valW) / 2;
    const half = (rb.w - labelW - valW) / 2 - 2;
    const rowH2 = Math.min(26, (rb.h - 30) / med.length);
    const y0 = rb.y + 18;
    vLine(ctx, p.line, zx, y0 - 2, y0 + rowH2 * med.length);
    med.forEach((v, k) => {
      const y = y0 + k * rowH2;
      const wv = (Math.abs(v) / lim) * half;
      ctx.fillStyle = v >= 0 ? p.up : p.down;
      ctx.fillRect(r1(v >= 0 ? zx + 1 : zx - wv), r1(y + rowH2 * 0.22), r1(Math.max(1, wv)), r1(rowH2 * 0.56));
      text(ctx, shortSector(cats[k] ?? ""), rb.x, y + rowH2 / 2, p.muted, "left", p.micro);
      text(ctx, signed(v), rb.x + rb.w, y + rowH2 / 2, v >= 0 ? p.up : p.down, "right", p.micro);
    });
    const axisY = y0 + rowH2 * med.length + 8;
    text(ctx, `${MINUS}${pct(lim, 1)}`, zx - half, axisY, p.faint, "left", p.micro);
    text(ctx, "0", zx, axisY, p.faint, "center", p.micro);
    text(ctx, `+${pct(lim, 1)}`, zx + half, axisY, p.faint, "right", p.micro);
  }
  return true;
};

// ---- Generic fallbacks (unknown apps) ----

/** Standardised heat grid of the main table's numeric columns. */
const heatGrid: Painter = (ctx, s, p, box) => {
  const t = s.table;
  const cols = numeric(t).filter((c) => !/rank|^n$|count/i.test(c.name)).slice(0, 24);
  if (cols.length === 0 || t.rows === 0) return false;
  const matrix = cols.map((c) => standardise(nums(c)));
  const nRows = Math.min(t.rows, 24);
  const cw = box.w / nRows;
  const ch = box.h / cols.length;
  for (let i = 0; i < nRows; i += 1) {
    for (let j = 0; j < cols.length; j += 1) {
      ctx.fillStyle = p.heat[heatIndex(matrix[j]?.[i] ?? Number.NaN)] ?? p.surface3;
      ctx.fillRect(r1(box.x + i * cw), r1(box.y + j * ch), r1(cw - 1), r1(ch - 1));
    }
  }
  return true;
};

/** Up to four numeric series against the first temporal / numeric column. */
const lines: Painter = (ctx, s, p, box) => {
  const t = s.table;
  const xc = t.columns.find((c) => c.temporal) ?? numeric(t)[0];
  if (xc === undefined) return false;
  const xv = nums(xc);
  const series = numeric(t).filter((c) => c !== xc).slice(0, 4).map((c) => nums(c)).filter((ys) => finite(ys).length > 1);
  if (series.length === 0) return false;
  const [x0, x1] = extent(xv);
  const [y0, y1] = pad(extent(series.flat()));
  const sx = (v: number): number => box.x + ((v - x0) / (x1 - x0)) * box.w;
  const sy = (v: number): number => box.y + box.h - ((v - y0) / (y1 - y0)) * box.h;
  for (let g = 0; g <= 4; g += 1) hLine(ctx, p.grid, box.x, box.x + box.w, box.y + (box.h * g) / 4);
  series.forEach((ys, k) => polyline(ctx, xv.map(sx), ys.map(sy), p.series[k] ?? p.accent, 1.5));
  return true;
};

const BY_CODE: Readonly<Record<string, Painter>> = {
  FSCORE: fscore,
  OSCBT: oscbt,
  BONDRV: bondrv,
  EQRV: eqrv,
  ECODASH: ecodash,
  TECHA: techa,
  EARNMON: earnmon,
};

const BY_KIND: Partial<Record<OutputKind, Painter>> = {
  Table: heatGrid,
  Heatmap: heatGrid,
  Line: lines,
  TimeSeries: lines,
};

function placeholder(ctx: Ctx, p: Palette, box: Box): void {
  for (let g = 0; g <= 4; g += 1) hLine(ctx, p.grid, box.x, box.x + box.w, box.y + (box.h * g) / 4);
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
  ctx.textBaseline = "middle";
  ctx.fillStyle = p.bg;
  ctx.fillRect(0, 0, THUMB_W, THUMB_H);
  const box: Box = { x: PAD, y: PAD - 2, w: THUMB_W - 2 * PAD, h: THUMB_H - 2 * PAD };
  const src = thumbnailSource(code);
  const painter = src === undefined ? undefined : (BY_CODE[src.code] ?? BY_KIND[src.kind]);
  let ok = false;
  if (src !== undefined && painter !== undefined) {
    ctx.save();
    try {
      ok = painter(ctx, src, p, box);
    } catch {
      ok = false;
    }
    ctx.restore();
  }
  if (!ok) {
    ctx.globalAlpha = 1;
    ctx.fillStyle = p.bg;
    ctx.fillRect(0, 0, THUMB_W, THUMB_H);
    placeholder(ctx, p, box);
  }
  return ok;
}

/** Repaints once the self-hosted UI font has loaded (canvas text would otherwise use a fallback). */
function repaintWhenFontsLoad(canvas: HTMLCanvasElement, code: string): void {
  const fonts = typeof document !== "undefined" ? (document as Document & { fonts?: FontFaceSet }).fonts : undefined;
  if (fonts === undefined || fonts.status === "loaded") return;
  void fonts.ready.then(() => {
    if (canvas.isConnected && canvas.dataset["state"] === "painted") paintThumbnail(canvas, code);
  });
}

/** A thumbnail canvas showing the quiet skeleton grid; `fillThumbnail` paints the real miniature. */
export function thumbnailSkeleton(code: string, label: string): HTMLCanvasElement {
  const canvas = document.createElement("canvas");
  canvas.className = "sq-thumb";
  canvas.setAttribute("role", "img");
  canvas.setAttribute("aria-label", label);
  canvas.setAttribute("aria-busy", "true");
  canvas.dataset["code"] = code;
  canvas.dataset["state"] = "loading";
  const dpr = thumbnailDpr();
  canvas.width = THUMB_W * dpr;
  canvas.height = THUMB_H * dpr;
  const ctx = canvas.getContext("2d");
  if (ctx !== null) {
    // Two token reads only: the full palette is read by the first real paint, off the first paint.
    const grid = readToken("--line-soft");
    ctx.setTransform(dpr, 0, 0, dpr, 0, 0);
    ctx.fillStyle = readToken("--bg");
    ctx.fillRect(0, 0, THUMB_W, THUMB_H);
    const box: Box = { x: PAD, y: PAD - 2, w: THUMB_W - 2 * PAD, h: THUMB_H - 2 * PAD };
    for (let g = 0; g <= 4; g += 1) hLine(ctx, grid, box.x, box.x + box.w, box.y + (box.h * g) / 4);
  }
  return canvas;
}

/** Paints the real miniature into a skeleton canvas (generates and caches the app's data on first use). */
export function fillThumbnail(canvas: HTMLCanvasElement): boolean {
  const code = canvas.dataset["code"] ?? "";
  const ok = paintThumbnail(canvas, code);
  canvas.dataset["state"] = "painted";
  canvas.removeAttribute("aria-busy");
  repaintWhenFontsLoad(canvas, code);
  return ok;
}

/** A canvas element with the thumbnail painted synchronously (Help Center detail pane). */
export function thumbnailCanvas(code: string, label: string): HTMLCanvasElement {
  const canvas = thumbnailSkeleton(code, label);
  fillThumbnail(canvas);
  return canvas;
}
