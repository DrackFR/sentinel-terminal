// Featured thumbnails (SPEC-0016 §4.12): deterministic Canvas miniatures of each sample app's MAIN
// view (the §4.13 layout of its first tab) at default params and the app's run `as_of`. The data is
// the small precomputed fixture `thumb-fixture.json` (see `thumb-types.ts`), so painting never runs
// a demo generator or decodes Arrow; the fixture is parsed once per session, on the first paint.
// No image assets, no clock, no randomness: identical pixels on every render. Colours come from
// `readToken` (and `shared/colour.ts` for the choropleth ramp, as the app's renderer mixes it);
// market colours only for signed data. The backing store is a fixed logical size × an integer
// device-pixel ratio, so card width never changes pixels. Every pane is clipped to its box.
import { readToken } from "../../../ui";
import { cssColor, mix, tokenRgba, type Rgba } from "../shared/colour";
import { OUTLINE_BOUNDS, worldOutline } from "../shared/world/outline";
import { choroDomain, choroLegend, choroPosition } from "./choro-domain";
import fixtureText from "./thumb-fixture.json?raw";
import type { BondrvThumb, EarnmonThumb, EcodashThumb, EqrvThumb, FscoreThumb, MiniSeries, MiniTable, Num, OscbtThumb, TechaThumb, ThumbCode, ThumbFixture } from "./thumb-types";
import { THUMB_CODES } from "./thumb-types";

/** Logical thumbnail size (CSS scales it to the card; 16:9). */
export const THUMB_W = 480;
export const THUMB_H = 270;
const PAD = 12;
/** Outline vertices closer than this (Manhattan, px) to the previous one are skipped. */
const MIN_STEP_PX = 1;

let fixture: ThumbFixture | undefined;

/** The parsed thumbnail fixture (parsed once per session, on first use). */
export function thumbFixture(): ThumbFixture {
  fixture ??= JSON.parse(fixtureText) as ThumbFixture;
  return fixture;
}

/** Tests: forget the parsed fixture. */
export function clearThumbnailCache(): void {
  fixture = undefined;
}

const norm = (code: string): string => code.replace(/^\./, "").toUpperCase();
const isThumbCode = (c: string): c is ThumbCode => (THUMB_CODES as readonly string[]).includes(c);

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
  readonly up: string;
  readonly down: string;
  readonly upFill: string;
  readonly downFill: string;
  readonly accent: string;
  readonly accentDim: string;
  readonly surface2: string;
  readonly surface3: string;
  readonly heat: readonly string[];
  readonly micro: string;
  readonly microStrong: string;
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
    up: readToken("--up"),
    down: readToken("--down"),
    upFill: readToken("--up-fill-strong"),
    downFill: readToken("--down-fill-strong"),
    accent: readToken("--accent"),
    accentDim: readToken("--accent-dim"),
    surface2: readToken("--surface-2"),
    surface3: readToken("--surface-3"),
    heat: (["--heat-n3", "--heat-n2", "--heat-n1", "--heat-0", "--heat-p1", "--heat-p2", "--heat-p3"] as const).map((t) => readToken(t)),
    micro: `400 ${micro} ${ui}`,
    microStrong: `500 ${micro} ${ui}`,
  };
}

/** A series colour from the fixture (a token name such as `series-1` or `text-muted`). */
const tokenColour = (name: string, fallback: string): string => (/^[a-z][a-z0-9-]*$/.test(name) ? readToken(`--${name}`) : fallback);

// ---- Data & drawing helpers ----

type Ctx = CanvasRenderingContext2D;
interface Box {
  readonly x: number;
  readonly y: number;
  readonly w: number;
  readonly h: number;
}

const val = (v: Num | undefined): number => (typeof v === "number" ? v : Number.NaN);
const vals = (xs: readonly Num[]): number[] => xs.map(val);
const finite = (xs: readonly number[]): number[] => xs.filter((v) => Number.isFinite(v));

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

function pad([lo, hi]: [number, number], f = 0.06): [number, number] {
  const s = (hi - lo) * f;
  return [lo - s, hi + s];
}

const r1 = (v: number): number => Math.round(v * 10) / 10;
/** Crisp 1px hairline coordinate. */
const hl = (v: number): number => Math.round(v) + 0.5;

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
const signedPct = (v: number, dp = 1): string => (Number.isFinite(v) && v > 0 ? `+${pct(v, dp)}` : pct(v, dp));
/** Grouped number with a true minus (the kit's format for map values). */
const grouped = (v: number, dp: number): string => {
  if (!Number.isFinite(v)) return "—";
  const s = Math.abs(v).toFixed(dp);
  const [int = "0", dec] = s.split(".");
  const body = `${int.replace(/\B(?=(\d{3})+(?!\d))/g, ",")}${dec !== undefined ? `.${dec}` : ""}`;
  return `${v < 0 && Number(s) !== 0 ? MINUS : ""}${body}`;
};

function textW(ctx: Ctx, t: string): number {
  const m = ctx.measureText(t) as TextMetrics | undefined;
  const w = m?.width;
  return typeof w === "number" && Number.isFinite(w) ? w : t.length * 5.6;
}

/** Shortens `t` with an ellipsis until it fits `w` (the font must be set). */
function fit(ctx: Ctx, t: string, w: number): string {
  if (w <= 0) return "";
  if (textW(ctx, t) <= w) return t;
  let k = t.length;
  while (k > 1 && textW(ctx, `${t.slice(0, k)}…`) > w) k -= 1;
  return `${t.slice(0, Math.max(1, k))}…`;
}

function text(ctx: Ctx, t: string, x: number, y: number, colour: string, align: CanvasTextAlign = "left", font?: string): void {
  if (font !== undefined) ctx.font = font;
  ctx.fillStyle = colour;
  ctx.textAlign = align;
  ctx.fillText(t, r1(x), r1(y));
}

/** Pane eyebrow (micro, uppercase, faint) at the pane's top-left, shortened to `maxW`. */
function eyebrow(ctx: Ctx, p: Palette, b: Box, label: string, maxW = b.w): void {
  ctx.font = p.microStrong;
  text(ctx, fit(ctx, label.toUpperCase(), maxW), b.x, b.y + 5, p.faint, "left");
}

/** Clips drawing to `b` for the duration of `draw`. */
function clipped(ctx: Ctx, b: Box, draw: () => void): void {
  ctx.save();
  ctx.beginPath();
  ctx.rect(b.x, b.y, b.w, b.h);
  ctx.clip();
  try {
    draw();
  } finally {
    ctx.restore();
  }
}

interface LegendItem {
  readonly label: string;
  readonly colour: string;
  readonly mark: "line" | "box" | "dash";
}

/** Right-aligned legend on one line ending at `right`; returns its left edge. */
function legend(ctx: Ctx, p: Palette, right: number, y: number, items: readonly LegendItem[]): number {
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
    else {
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
  return x;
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

function vLine(ctx: Ctx, colour: string, x: number, y0: number, y1: number, dash: readonly number[] = []): void {
  ctx.strokeStyle = colour;
  ctx.lineWidth = 1;
  ctx.setLineDash(dash as number[]);
  ctx.beginPath();
  ctx.moveTo(hl(x), r1(y0));
  ctx.lineTo(hl(x), r1(y1));
  ctx.stroke();
  ctx.setLineDash([]);
}

const DASHES: Readonly<Record<string, readonly number[]>> = { dashed: [3, 3], dotted: [1, 2] };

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

/** Filled band between two series (alpha fill; canvas-only area use). */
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
function yAxis(ctx: Ctx, p: Palette, plot: Box, lo: number, hi: number, label: (v: number) => string, target = 3): (v: number) => number {
  const sy = (v: number): number => plot.y + plot.h - ((v - lo) / (hi - lo || 1)) * plot.h;
  ctx.font = p.micro;
  for (const t of ticks(lo, hi, target)) {
    const y = sy(t);
    if (y < plot.y - 0.5 || y > plot.y + plot.h + 0.5) continue;
    hLine(ctx, p.grid, plot.x, plot.x + plot.w, y);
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

const shortSector = (s: string): string => s.replace(/^Sector\s+/i, "");

/** Splits a box horizontally by weights with `gap` between parts. */
function columns(b: Box, weights: readonly number[], gap: number): Box[] {
  const total = weights.reduce((a, w) => a + w, 0) || 1;
  const free = b.w - gap * (weights.length - 1);
  let x = b.x;
  return weights.map((w) => {
    const bw = (free * w) / total;
    const out = { x, y: b.y, w: bw, h: b.h };
    x += bw + gap;
    return out;
  });
}

/** Splits a box vertically by weights with `gap` between parts. */
function rows(b: Box, weights: readonly number[], gap: number): Box[] {
  const total = weights.reduce((a, w) => a + w, 0) || 1;
  const free = b.h - gap * (weights.length - 1);
  let y = b.y;
  return weights.map((w) => {
    const bh = (free * w) / total;
    const out = { x: b.x, y, w: b.w, h: bh };
    y += bh + gap;
    return out;
  });
}

const ROW_H = 15;

/**
 * A table pane as the app's Table renderer shows it: eyebrow, header row, rows with heat cells
 * (the 7-step heat ramp), signed tones and the selected row's accent bar; clipped to its box.
 */
function tablePane(ctx: Ctx, p: Palette, b: Box, title: string, t: MiniTable): void {
  clipped(ctx, b, () => {
    eyebrow(ctx, p, b, title);
    const total = t.cols.reduce((a, c) => a + c.w, 0) || 1;
    const xs: number[] = [];
    let cx = b.x;
    for (const c of t.cols) {
      xs.push(cx);
      cx += (b.w * c.w) / total;
    }
    const widthOf = (k: number): number => ((xs[k + 1] ?? b.x + b.w) - (xs[k] ?? b.x));
    const anchor = (k: number, align: "l" | "r" | "c"): [number, CanvasTextAlign] => {
      const x = xs[k] ?? b.x;
      const w = widthOf(k);
      return align === "l" ? [x + 3, "left"] : align === "r" ? [x + w - 3, "right"] : [x + w / 2, "center"];
    };
    const headY = b.y + 20;
    ctx.font = p.microStrong;
    t.cols.forEach((c, k) => {
      const [x, align] = anchor(k, c.align);
      text(ctx, fit(ctx, c.label.toUpperCase(), widthOf(k) - 4), x, headY, p.faint, align);
    });
    hLine(ctx, p.line, b.x, b.x + b.w, headY + 7);
    const top = headY + 8;
    const n = Math.min(t.rows.length, Math.floor((b.y + b.h - top) / ROW_H));
    for (let i = 0; i < n; i += 1) {
      const row = t.rows[i];
      if (row === undefined) continue;
      const y = top + i * ROW_H;
      const mid = y + ROW_H / 2;
      const sel = i === t.selected;
      if (sel) {
        ctx.fillStyle = p.accentDim;
        ctx.fillRect(b.x, y, b.w, ROW_H - 1);
        ctx.fillStyle = p.accent;
        ctx.fillRect(b.x, y, 1, ROW_H - 1);
      }
      t.cols.forEach((c, k) => {
        const cell = row.cells[k] ?? "";
        const step = row.heat[k];
        const w = widthOf(k);
        if (c.heat && typeof step === "number") {
          ctx.fillStyle = p.heat[Math.max(0, Math.min(6, step + 3))] ?? p.surface3;
          ctx.fillRect(r1((xs[k] ?? 0) + 1), r1(y + 1), r1(w - 2), ROW_H - 3);
        }
        const tone = row.tone[k] ?? 0;
        const colour = tone > 0 ? p.up : tone < 0 ? p.down : k === 0 && sel ? p.strong : c.align === "l" && k > 0 ? p.muted : p.text;
        ctx.font = k === 0 ? p.microStrong : p.micro;
        const [x, align] = anchor(k, c.align);
        text(ctx, fit(ctx, shortSector(cell), w - 5), x, mid, colour, align);
      });
      hLine(ctx, p.grid, b.x, b.x + b.w, y + ROW_H - 1);
    }
  });
}

/** Line / area / band chart pane over an evenly spaced x axis with a right value gutter. */
function seriesPane(ctx: Ctx, p: Palette, b: Box, title: string, series: readonly MiniSeries[], opts: { band?: { hi: readonly Num[]; lo: readonly Num[]; colour: string }; guides?: readonly number[]; label: (v: number) => string; legend?: boolean; last?: boolean }): void {
  clipped(ctx, b, () => {
    const gutter = 28;
    const legendLeft = opts.legend === false ? b.x + b.w : legend(ctx, p, b.x + b.w, b.y + 5, series.map((s) => ({ label: s.label, colour: tokenColour(s.colour, p.accent), mark: s.dash !== undefined ? ("dash" as const) : ("line" as const) })));
    eyebrow(ctx, p, b, title, Math.max(40, legendLeft - b.x - 6));
    const plot: Box = { x: b.x, y: b.y + 16, w: b.w - gutter, h: b.h - 18 };
    const all = [...series.flatMap((s) => vals(s.ys)), ...(opts.band !== undefined ? [...vals(opts.band.hi), ...vals(opts.band.lo)] : []), ...(opts.guides ?? [])];
    const [lo, hi] = pad(extent(all));
    const sy = yAxis(ctx, p, plot, lo, hi, opts.label, 3);
    const len = Math.max(...series.map((s) => s.ys.length), opts.band?.hi.length ?? 0, 2);
    const px = Array.from({ length: len }, (_, i) => plot.x + (i / (len - 1)) * plot.w);
    clipped(ctx, plot, () => {
      for (const g of opts.guides ?? []) hLine(ctx, p.lineStrong, plot.x, plot.x + plot.w, sy(g), [2, 3]);
      if (opts.band !== undefined) band(ctx, px, vals(opts.band.hi).map(sy), vals(opts.band.lo).map(sy), tokenColour(opts.band.colour, p.muted), 0.12);
      for (const s of series) {
        const colour = tokenColour(s.colour, p.accent);
        const ys = vals(s.ys).map(sy);
        if (s.fill === true) band(ctx, px, ys, px.map(() => plot.y + plot.h), colour, 0.14);
        polyline(ctx, px, ys, colour, s.dash !== undefined ? 1 : 1.4, s.dash !== undefined ? (DASHES[s.dash] ?? []) : []);
      }
    });
    hLine(ctx, p.line, plot.x, plot.x + plot.w, plot.y + plot.h);
    const first = series[0];
    const last = first !== undefined ? val(first.ys[first.ys.length - 1]) : Number.NaN;
    if (opts.last !== false && first !== undefined && Number.isFinite(last)) lastTag(ctx, p, plot, sy(last), opts.label(last), tokenColour(first.colour, p.accent));
  });
}

// ---- Painters (one per sample: the app's main view) ----

/** .FSCORE — main tab "Final score": the ranked table with heat-coloured scores. */
function fscore(ctx: Ctx, d: FscoreThumb, p: Palette, b: Box): boolean {
  if (d.table.rows.length === 0) return false;
  tablePane(ctx, p, b, d.title, d.table);
  // Heat legend (low → high), as the score heat reads.
  clipped(ctx, { ...b, h: 12 }, () =>
    legend(ctx, p, b.x + b.w, b.y + 5, [
      { label: "low", colour: p.heat[1] ?? p.down, mark: "box" },
      { label: "high", colour: p.heat[5] ?? p.up, mark: "box" },
    ]),
  );
  return true;
}

/** .OSCBT — main view: the return-density chart (clipped to the app's view) over the sector bars. */
function oscbt(ctx: Ctx, d: OscbtThumb, p: Palette, b: Box): boolean {
  if (d.kde.x.length < 2 || d.kde.series.length === 0) return false;
  const [top, bottom] = rows(b, [1, 1], 8) as [Box, Box];
  const gutter = 30;
  clipped(ctx, top, () => {
    const left = legend(ctx, p, top.x + top.w, top.y + 5, d.kde.series.map((s) => ({ label: s.label, colour: tokenColour(s.colour, p.accent), mark: s.dash !== undefined ? ("dash" as const) : ("line" as const) })));
    eyebrow(ctx, p, top, d.kdeTitle, Math.max(40, left - top.x - 6));
    const plot: Box = { x: top.x, y: top.y + 16, w: top.w - gutter, h: top.h - 28 };
    const [x0, x1] = d.kde.view;
    const sx = (v: number): number => plot.x + ((v - x0) / (x1 - x0 || 1)) * plot.w;
    const [, yMax] = extent(d.kde.series.flatMap((s) => vals(s.ys)));
    const sy = (v: number): number => plot.y + plot.h - (v / (yMax * 1.08 || 1)) * plot.h;
    ctx.font = p.micro;
    for (const t of ticks(x0, x1, 5)) {
      const x = sx(t);
      vLine(ctx, t === 0 ? p.line : p.grid, x, plot.y, plot.y + plot.h);
      text(ctx, pct(t), x, plot.y + plot.h + 7, p.faint, "center");
    }
    hLine(ctx, p.line, plot.x, plot.x + plot.w, plot.y + plot.h);
    clipped(ctx, plot, () => {
      const px = d.kde.x.map(sx);
      for (const s of d.kde.series) {
        const colour = tokenColour(s.colour, p.accent);
        const py = vals(s.ys).map(sy);
        if (s.fill === true) band(ctx, px, py, px.map(() => plot.y + plot.h), colour, 0.16);
        polyline(ctx, px, py, colour, 1.4, s.dash !== undefined ? (DASHES[s.dash] ?? []) : []);
      }
      if (d.kde.guide !== null) vLine(ctx, p.accent, sx(d.kde.guide), plot.y, plot.y + plot.h, [2, 2]);
    });
  });
  clipped(ctx, bottom, () => {
    const series = d.bars.series;
    const left = legend(ctx, p, bottom.x + bottom.w, bottom.y + 5, series.map((s) => ({ label: s.label, colour: tokenColour(s.colour, p.accent), mark: "box" as const })));
    eyebrow(ctx, p, bottom, d.barsTitle, Math.max(40, left - bottom.x - 6));
    const plot: Box = { x: bottom.x, y: bottom.y + 16, w: bottom.w - gutter, h: bottom.h - 28 };
    const all = [...series.flatMap((s) => vals(s.ys)), ...(d.bars.guide !== null ? [d.bars.guide] : []), 0];
    const [lo, hi] = pad(extent(all), 0.08);
    const sy = yAxis(ctx, p, plot, lo, hi, (v) => pct(v), 3);
    const n = d.bars.categories.length;
    const groupW = plot.w / Math.max(1, n);
    const barW = (groupW * 0.72) / Math.max(1, series.length);
    clipped(ctx, plot, () => {
      d.bars.categories.forEach((_, k) => {
        series.forEach((s, j) => {
          const v = val(s.ys[k]);
          if (!Number.isFinite(v)) return;
          ctx.fillStyle = tokenColour(s.colour, p.accent);
          const x = plot.x + k * groupW + groupW * 0.14 + j * barW;
          const y0 = sy(0);
          const y1 = sy(v);
          ctx.fillRect(r1(x), r1(Math.min(y0, y1)), r1(Math.max(1, barW - 1)), r1(Math.max(1, Math.abs(y1 - y0))));
        });
      });
      hLine(ctx, p.line, plot.x, plot.x + plot.w, sy(0));
      if (d.bars.guide !== null) hLine(ctx, p.accent, plot.x, plot.x + plot.w, sy(d.bars.guide), [2, 2]);
    });
    ctx.font = p.micro;
    d.bars.categories.forEach((c, k) => text(ctx, fit(ctx, shortSector(c), groupW - 2), plot.x + k * groupW + groupW / 2, plot.y + plot.h + 7, p.faint, "center"));
  });
  return true;
}

/** .BONDRV — main view: the z-score matrix on top, the pair spreads and the pair z-score below. */
function bondrv(ctx: Ctx, d: BondrvThumb, p: Palette, b: Box): boolean {
  const n = d.matrix.labels.length;
  if (n === 0) return false;
  const [top, bottom] = rows(b, [1.25, 1], 8) as [Box, Box];
  clipped(ctx, top, () => {
    eyebrow(ctx, p, top, d.matrixTitle);
    const labelW = 34;
    const headH = 10;
    const gx = top.x + labelW;
    const gy = top.y + 14 + headH;
    const cw = (top.w - labelW) / n;
    const ch = (top.y + top.h - gy) / n;
    ctx.font = p.micro;
    d.matrix.labels.forEach((l, j) => {
      if (cw >= 14) text(ctx, fit(ctx, l, cw - 1), gx + j * cw + cw / 2, gy - 5, j === d.matrix.selected[1] ? p.accent : p.faint, "center");
    });
    for (let i = 0; i < n; i += 1) {
      if (ch >= 7) text(ctx, fit(ctx, d.matrix.labels[i] ?? "", labelW - 4), gx - 4, gy + i * ch + ch / 2, i === d.matrix.selected[0] ? p.accent : p.muted, "right");
      for (let j = 0; j < n; j += 1) {
        const step = d.matrix.steps[i]?.[j];
        ctx.fillStyle = typeof step === "number" ? (p.heat[step + 3] ?? p.surface3) : p.surface2;
        ctx.fillRect(r1(gx + j * cw), r1(gy + i * ch), r1(cw - 1), r1(Math.max(1, ch - 1)));
      }
    }
    const [si, sj] = d.matrix.selected;
    if (si >= 0 && sj >= 0) {
      ctx.strokeStyle = p.accent;
      ctx.lineWidth = 1.5;
      ctx.strokeRect(r1(gx + sj * cw), r1(gy + si * ch), r1(cw - 1), r1(Math.max(1, ch - 1)));
    }
  });
  const [left, right] = columns(bottom, [1, 1], 14) as [Box, Box];
  seriesPane(ctx, p, left, d.spreadTitle, d.spread, { label: (v) => fmt(v), legend: false });
  seriesPane(ctx, p, right, d.zTitle, [d.z], { label: (v) => fmt(v, 0), guides: [-2, 0, 2], legend: false, last: false });
  return true;
}

/** .EQRV — main view: the index members table (z-scores heat-coloured) beside the metric history. */
function eqrv(ctx: Ctx, d: EqrvThumb, p: Palette, b: Box): boolean {
  if (d.table.rows.length === 0) return false;
  const [left, right] = columns(b, [1.4, 1], 14) as [Box, Box];
  tablePane(ctx, p, left, d.tableTitle, d.table);
  const h = d.history;
  seriesPane(
    ctx,
    p,
    right,
    d.historyTitle,
    [
      { label: "Metric", colour: "series-1", ys: h.metric },
      { label: "Mean", colour: "text-muted", ys: h.mean, dash: "dashed" },
      { label: "Sector", colour: "series-3", ys: h.sector },
    ],
    { band: { hi: h.upper, lo: h.lower, colour: "text-muted" }, label: (v) => fmt(v, 0), legend: false },
  );
  return true;
}

/** .ECODASH — main view: the choropleth (the renderer's colour domain and scale bar), the selected country's history below it, the latest-releases table on the right. */
function ecodash(ctx: Ctx, d: EcodashThumb, p: Palette, b: Box): boolean {
  const m = d.map;
  const values = vals(m.values);
  if (m.iso3.length === 0 || finite(values).length === 0) return false;
  const [leftCol, right] = columns(b, [1.5, 1], 14) as [Box, Box];
  const [mapBox, seriesBox] = rows(leftCol, [1.25, 1], 8) as [Box, Box];
  const dom = choroDomain(values, m.diverging, m.mid);
  const stops = (names: readonly `--${string}`[]): Rgba[] => names.map((n) => tokenRgba(n));
  const POS = stops(["--heat-0", "--heat-p1", "--heat-p2", "--heat-p3"]);
  const NEG = stops(["--heat-0", "--heat-n1", "--heat-n2", "--heat-n3"]);
  const ramp = (cols: readonly Rgba[], t: number): string => {
    const k = Math.max(0, Math.min(1, t)) * (cols.length - 1);
    const i = Math.min(cols.length - 2, Math.floor(k));
    return cssColor(mix(cols[i] as Rgba, cols[i + 1] as Rgba, k - i));
  };
  const colourOf = (v: number): string => {
    const pos = choroPosition(dom, v);
    return ramp(pos.side === "pos" ? POS : NEG, pos.t);
  };
  const byIso = new Map<string, number>();
  m.iso3.forEach((iso, i) => byIso.set(iso, values[i] ?? Number.NaN));
  const valueText = (v: number): string => `${grouped(v, m.dp)}${m.unit}`;
  clipped(ctx, mapBox, () => {
    eyebrow(ctx, p, mapBox, d.mapTitle);
    const area: Box = { x: mapBox.x, y: mapBox.y + 12, w: mapBox.w, h: mapBox.h - 12 };
    const lonSpan = OUTLINE_BOUNDS.maxLon - OUTLINE_BOUNDS.minLon;
    const latSpan = OUTLINE_BOUNDS.maxLat - OUTLINE_BOUNDS.minLat;
    const scale = Math.min(area.w / lonSpan, area.h / latSpan);
    const ox = area.x + (area.w - lonSpan * scale) / 2;
    const oy = area.y + (area.h - latSpan * scale) / 2;
    const noData = readToken("--surface-2");
    // At miniature scale most outline vertices fall within a pixel of the previous one: skip those
    // (the shape is unchanged at this size; the path holds a few thousand points instead of ~11k).
    const trace = (rings: readonly Float32Array[]): void => {
      ctx.beginPath();
      for (const ring of rings) {
        let lx = Number.NaN;
        let ly = Number.NaN;
        for (let i = 0; i + 1 < ring.length; i += 2) {
          const x = r1(ox + ((ring[i] ?? 0) - OUTLINE_BOUNDS.minLon) * scale);
          const y = r1(oy + (OUTLINE_BOUNDS.maxLat - (ring[i + 1] ?? 0)) * scale);
          if (i === 0) ctx.moveTo(x, y);
          else if (Math.abs(x - lx) + Math.abs(y - ly) < MIN_STEP_PX && i + 2 < ring.length) continue;
          else ctx.lineTo(x, y);
          lx = x;
          ly = y;
        }
        ctx.closePath();
      }
    };
    ctx.lineJoin = "round";
    let selected: readonly Float32Array[] | undefined;
    for (const shape of worldOutline()) {
      const v = byIso.get(shape.iso3);
      trace(shape.rings);
      ctx.fillStyle = v !== undefined && Number.isFinite(v) ? colourOf(v) : noData;
      ctx.fill("evenodd");
      ctx.lineWidth = 0.4;
      ctx.strokeStyle = p.bg;
      ctx.stroke();
      if (shape.iso3 === m.selected) selected = shape.rings;
    }
    if (selected !== undefined) {
      trace(selected);
      ctx.lineWidth = 1.25;
      ctx.strokeStyle = p.accent;
      ctx.stroke();
    }
    // Scale bar (bottom-left, over the ocean): the renderer's domain, ends and middle.
    const lg = choroLegend(dom);
    const lw = Math.round(Math.min(110, area.w * 0.4));
    const lx = area.x + 2;
    const ly = area.y + area.h - 16;
    const steps = Math.max(1, Math.round(lw / 2));
    for (let k = 0; k < steps; k += 1) {
      const v = dom.diverging ? dom.mid - dom.spread + (2 * dom.spread * k) / (steps - 1 || 1) : dom.vMin + ((dom.vMax - dom.vMin) * k) / (steps - 1 || 1);
      ctx.fillStyle = colourOf(v);
      ctx.fillRect(r1(lx + (k * lw) / steps), r1(ly), r1(lw / steps + 0.5), 5);
    }
    ctx.strokeStyle = p.line;
    ctx.lineWidth = 1;
    ctx.strokeRect(lx - 0.5, ly - 0.5, lw + 1, 6);
    ctx.font = p.micro;
    text(ctx, `${lg.loPrefix}${valueText(lg.lo)}`, lx, ly + 11, p.muted, "left");
    text(ctx, valueText(lg.midValue), lx + lw / 2, ly + 11, p.muted, "center");
    text(ctx, `${lg.hiPrefix}${valueText(lg.hi)}`, lx + lw, ly + 11, p.muted, "right");
    if (m.legendTitle !== "") text(ctx, fit(ctx, m.legendTitle, area.w - 4), lx, ly - 7, p.faint, "left", p.microStrong);
  });
  const hist = d.series;
  seriesPane(ctx, p, seriesBox, d.seriesTitle, hist, { label: (v) => fmt(v, 1), legend: false });
  tablePane(ctx, p, right, d.tableTitle, d.table);
  return true;
}

/** .TECHA — main output "Price and indicators": candles, moving averages, Bollinger band, volume, RSI and MACD over the whole window. */
function techa(ctx: Ctx, d: TechaThumb, p: Palette, b: Box): boolean {
  const s = d.bars;
  const c = vals(s.c);
  const n = c.length;
  if (n < 10) return false;
  const o = vals(s.o);
  const h = vals(s.h);
  const l = vals(s.l);
  const v = vals(s.v);
  const up = vals(s.upper);
  const lo = vals(s.lower);
  const gutter = 32;
  const pw = b.w - gutter;
  const priceH = Math.round(b.h * 0.58);
  const price: Box = { x: b.x, y: b.y + 14, w: pw, h: priceH - 14 };
  const fast = readToken("--series-1");
  const slow = readToken("--series-3");
  const left = legend(ctx, p, b.x + b.w, b.y + 5, [
    { label: "SMA fast", colour: fast, mark: "line" },
    { label: "SMA slow", colour: slow, mark: "line" },
    { label: "Bollinger", colour: p.faint, mark: "dash" },
  ]);
  eyebrow(ctx, p, b, d.title, Math.max(40, left - b.x - 6));
  const step = pw / n;
  const xs = c.map((_, i) => price.x + i * step + step / 2);
  const [y0, y1] = pad(extent([...l, ...h, ...finite(up), ...finite(lo)]), 0.04);
  const sy = yAxis(ctx, p, price, y0, y1, (x) => fmt(x, 0), 4);
  clipped(ctx, price, () => {
    const [, vMax] = extent(v);
    const vh = price.h * 0.22;
    for (let i = 0; i < n; i += 1) {
      const rising = (c[i] ?? 0) >= (o[i] ?? 0);
      const hgt = ((v[i] ?? 0) / (vMax || 1)) * vh;
      ctx.fillStyle = rising ? p.upFill : p.downFill;
      ctx.fillRect(r1(price.x + i * step + step * 0.15), r1(price.y + price.h - hgt), r1(Math.max(1, step * 0.7)), r1(hgt));
    }
    band(ctx, xs, up.map(sy), lo.map(sy), p.accent, 0.07);
    polyline(ctx, xs, up.map(sy), p.faint, 1, [2, 2]);
    polyline(ctx, xs, lo.map(sy), p.faint, 1, [2, 2]);
    for (let i = 0; i < n; i += 1) {
      const cv = c[i] ?? Number.NaN;
      const ov = o[i] ?? cv;
      if (!Number.isFinite(cv) || !Number.isFinite(ov)) continue;
      ctx.fillStyle = cv >= ov ? p.up : p.down;
      const x = price.x + i * step;
      const hiY = sy(h[i] ?? Math.max(cv, ov));
      const loY = sy(l[i] ?? Math.min(cv, ov));
      ctx.fillRect(r1(x + step / 2 - 0.5), r1(hiY), 1, r1(Math.max(1, loY - hiY)));
      const top = sy(Math.max(cv, ov));
      ctx.fillRect(r1(x + step * 0.16), r1(top), r1(Math.max(1, step * 0.68)), r1(Math.max(1, sy(Math.min(cv, ov)) - top)));
    }
    polyline(ctx, xs, vals(s.slow).map(sy), slow, 1.25);
    polyline(ctx, xs, vals(s.fast).map(sy), fast, 1.25);
  });
  const last = c[n - 1] ?? Number.NaN;
  const prev = c[n - 2] ?? last;
  if (Number.isFinite(last)) lastTag(ctx, p, price, sy(last), fmt(last, 2), last >= prev ? p.up : p.down);
  // RSI pane.
  const rsiBox: Box = { x: b.x, y: b.y + priceH + 6, w: pw, h: Math.round(b.h * 0.19) };
  const ry = (x: number): number => rsiBox.y + rsiBox.h - (x / 100) * rsiBox.h;
  hLine(ctx, p.line, rsiBox.x, rsiBox.x + rsiBox.w, rsiBox.y - 3);
  for (const g of [30, 70]) {
    hLine(ctx, p.grid, rsiBox.x, rsiBox.x + rsiBox.w, ry(g), [2, 3]);
    text(ctx, String(g), rsiBox.x + rsiBox.w + 4, ry(g), p.faint, "left", p.micro);
  }
  clipped(ctx, rsiBox, () => polyline(ctx, xs, vals(s.rsi).map(ry), readToken("--series-6"), 1.25));
  text(ctx, "RSI", rsiBox.x + 2, rsiBox.y + 5, p.faint, "left", p.microStrong);
  // MACD pane.
  const mb: Box = { x: b.x, y: rsiBox.y + rsiBox.h + 8, w: pw, h: b.y + b.h - (rsiBox.y + rsiBox.h + 8) };
  hLine(ctx, p.line, mb.x, mb.x + mb.w, mb.y - 3);
  const macd = vals(s.macd);
  const sig = vals(s.signal);
  const hist = vals(s.hist);
  const mLim = Math.max(1e-9, ...finite([...macd, ...sig, ...hist]).map((x) => Math.abs(x)));
  const my = (x: number): number => mb.y + mb.h / 2 - (x / mLim) * (mb.h / 2);
  clipped(ctx, mb, () => {
    for (let i = 0; i < n; i += 1) {
      const x = hist[i] ?? Number.NaN;
      if (!Number.isFinite(x)) continue;
      ctx.fillStyle = x >= 0 ? p.upFill : p.downFill;
      const top = Math.min(my(x), my(0));
      ctx.fillRect(r1(mb.x + i * step + step * 0.15), r1(top), r1(Math.max(1, step * 0.7)), r1(Math.max(0.5, Math.abs(my(x) - my(0)))));
    }
    polyline(ctx, xs, sig.map(my), slow, 1);
    polyline(ctx, xs, macd.map(my), fast, 1.25);
  });
  text(ctx, "MACD", mb.x + 2, mb.y + 5, p.faint, "left", p.microStrong);
  text(ctx, "0", mb.x + mb.w + 4, my(0), p.faint, "left", p.micro);
  return true;
}

/**
 * .EARNMON — main view: the bubble chart is pending (the app reports that its renderer is not
 * available yet, so the miniature shows a "Bubble chart pending" tag in its place, never bubbles),
 * the median reaction by sector below it and the Reporters table on the right.
 */
function earnmon(ctx: Ctx, d: EarnmonThumb, p: Palette, b: Box): boolean {
  if (d.table.rows.length === 0) return false;
  const [leftCol, right] = columns(b, [1.2, 1], 14) as [Box, Box];
  const [pending, barsBox] = rows(leftCol, [1, 1], 8) as [Box, Box];
  clipped(ctx, pending, () => {
    eyebrow(ctx, p, pending, d.pendingTitle);
    const frame: Box = { x: pending.x, y: pending.y + 14, w: pending.w, h: pending.h - 16 };
    ctx.strokeStyle = p.lineStrong;
    ctx.lineWidth = 1;
    ctx.setLineDash([2, 2]);
    ctx.strokeRect(hl(frame.x), hl(frame.y), Math.round(frame.w - 1), Math.round(frame.h - 1));
    ctx.setLineDash([]);
    text(ctx, "Bubble chart pending", frame.x + frame.w / 2, frame.y + frame.h / 2, p.muted, "center", p.microStrong);
  });
  clipped(ctx, barsBox, () => {
    eyebrow(ctx, p, barsBox, d.barsTitle);
    const values = vals(d.bars.values);
    const plot: Box = { x: barsBox.x, y: barsBox.y + 16, w: barsBox.w - 34, h: barsBox.h - 28 };
    const lim = Math.max(1e-9, ...finite(values).map((x) => Math.abs(x)));
    const sy = (x: number): number => plot.y + plot.h / 2 - (x / lim) * (plot.h / 2);
    const n = Math.max(1, values.length);
    const bw = plot.w / n;
    values.forEach((x, k) => {
      if (!Number.isFinite(x)) return;
      ctx.fillStyle = x >= 0 ? p.up : p.down;
      const top = Math.min(sy(x), sy(0));
      ctx.fillRect(r1(plot.x + k * bw + bw * 0.18), r1(top), r1(Math.max(1, bw * 0.64)), r1(Math.max(1, Math.abs(sy(x) - sy(0)))));
    });
    hLine(ctx, p.line, plot.x, plot.x + plot.w, sy(0));
    ctx.font = p.micro;
    text(ctx, `+${pct(lim, 1)}`, plot.x + plot.w + 4, sy(lim), p.faint, "left");
    text(ctx, "0", plot.x + plot.w + 4, sy(0), p.faint, "left");
    text(ctx, signedPct(-lim), plot.x + plot.w + 4, sy(-lim), p.faint, "left");
    d.bars.categories.forEach((c, k) => text(ctx, fit(ctx, shortSector(c), bw - 1), plot.x + k * bw + bw / 2, plot.y + plot.h + 7, p.faint, "center"));
  });
  tablePane(ctx, p, right, d.tableTitle, d.table);
  return true;
}

type Painter<K extends ThumbCode> = (ctx: Ctx, d: ThumbFixture[K], p: Palette, box: Box) => boolean;
const PAINTERS: { readonly [K in ThumbCode]: Painter<K> } = { FSCORE: fscore, OSCBT: oscbt, BONDRV: bondrv, EQRV: eqrv, ECODASH: ecodash, TECHA: techa, EARNMON: earnmon };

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
 * no 2D context exists or the sample has no miniature (a quiet placeholder grid is drawn instead).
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
  const key = norm(code);
  let ok = false;
  if (isThumbCode(key)) {
    ctx.save();
    try {
      const painter = PAINTERS[key] as Painter<ThumbCode>;
      ok = painter(ctx, thumbFixture()[key], p, box);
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

/**
 * An unpainted thumbnail canvas: the backing store is sized but nothing is drawn (no 2D context is
 * even created) — the frame's CSS skeleton shows until `fillThumbnail` paints the miniature.
 */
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
  return canvas;
}

/** Repaints once the self-hosted UI font has loaded (canvas text would otherwise use a fallback). */
function repaintWhenFontsLoad(canvas: HTMLCanvasElement, code: string): void {
  const fonts = typeof document !== "undefined" ? (document as Document & { fonts?: FontFaceSet }).fonts : undefined;
  if (fonts === undefined || fonts.status === "loaded") return;
  void fonts.ready.then(() => {
    if (canvas.isConnected && canvas.dataset["state"] === "painted") paintThumbnail(canvas, code);
  });
}

/** Paints the miniature into a skeleton canvas (one paint; a second only if the UI font was still loading). */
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
