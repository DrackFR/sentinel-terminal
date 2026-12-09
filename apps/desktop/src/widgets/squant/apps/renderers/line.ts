// `Line` renderer (SPEC-0016 §4.5): Canvas 2D lines over a numeric or date x (≤ 8 series), e.g. a
// return distribution or a short score history. Arrow shape: `x` (numeric or date; else the first
// numeric/date column) + one numeric column per series. Options:
//   series: [{ column, label, color?, fill?, dash?: "dashed" | "dotted", note? }]
//   xLabel / yLabel   axis titles (the unit), xFormat / format   value formats ("pct", "bp", …)
//   xRange: [lo, hi]  clip the visible x range (central mass); points outside are not drawn
//   edges: { left?, right? }   overflow notes drawn at the clipped edges (e.g. "3 runs › 140%")
//   xGuides: [{ value, label, tone?: "accent" | "muted" }]   labelled vertical reference lines
//   guides: [{ value, label }]   labelled horizontal reference lines
//   lastTags: boolean   last-value tags on the y axis (default: on for a date x)
// Hover / arrow keys move a crosshair over x; the legend shows the values under it.
import { readToken } from "../../../../ui";
import { type DecodedTable, decodeArrow, numbers, renderOptions } from "../../shared/arrow";
import type { OutputRenderer } from "../contracts";
import {
  type Dash,
  type LegendItem,
  type PlotModel,
  type Rect,
  type ValueFormat,
  axisTitle,
  cssColor,
  dashOf,
  dashPattern,
  dateTicks,
  fmtOpt,
  fmtValue,
  font,
  mountCanvasChart,
  niceTicks,
  obj,
  paintYAxis,
  parseColor,
  seriesOpts,
  seriesToken,
  spread,
  valueTag,
  yGutter,
} from "./canvas";

export interface LineSeries {
  readonly label: string;
  readonly token: `--${string}`;
  readonly values: readonly number[];
  readonly fill: boolean;
  readonly dash: Dash;
  readonly note: string | undefined;
}
interface Guide {
  readonly value: number;
  readonly label: string;
  readonly tone: "accent" | "muted";
}
export interface LineData {
  readonly x: readonly number[];
  readonly series: readonly LineSeries[];
  readonly xLabel: string;
  readonly yLabel: string;
  readonly xFormat: ValueFormat | undefined;
  readonly yFormat: ValueFormat | undefined;
  readonly xRange: readonly [number, number] | undefined;
  readonly edges: { readonly left: string; readonly right: string };
  readonly xGuides: readonly Guide[];
  readonly guides: readonly Guide[];
  readonly lastTags: boolean;
  readonly yMin: number | undefined;
  readonly yMax: number | undefined;
}

function guidesOf(v: unknown): Guide[] {
  if (!Array.isArray(v)) return [];
  return v
    .map(obj)
    .filter((g) => typeof g["value"] === "number" && Number.isFinite(g["value"]))
    .map((g) => ({ value: g["value"] as number, label: typeof g["label"] === "string" ? g["label"] : "", tone: g["tone"] === "accent" ? "accent" : "muted" }));
}

/** Line data from an Arrow buffer: the output's `squant.render` options over the host options. */
export function lineData(buf: ArrayBuffer, base: Readonly<Record<string, unknown>>): LineData {
  const t = decodeArrow(buf);
  return lineDataFrom(t, { ...base, ...renderOptions(t.metadata) });
}

/** Line data from a decoded table and options (exported for the Table renderer's compact chart). */
export function lineDataFrom(t: DecodedTable, o: Readonly<Record<string, unknown>>, xName?: string): LineData {
  const xCol =
    t.columns.find((c) => c.name === (xName ?? "x")) ??
    (xName === undefined ? (t.columns.find((c) => c.temporal) ?? t.columns.find((c) => c.numeric)) : undefined) ??
    t.columns.find((c) => c.numeric);
  const xKey = xCol?.name ?? "x";
  let specs = seriesOpts(o["series"]).filter((s) => t.columns.some((c) => c.name === s.column && c.numeric));
  if (specs.length === 0) specs = t.columns.filter((c) => c.numeric && c.name !== xKey).map((c) => ({ column: c.name, label: c.name.replace(/_/g, " ") }));
  const range = Array.isArray(o["xRange"]) && typeof o["xRange"][0] === "number" && typeof o["xRange"][1] === "number" && o["xRange"][1] > o["xRange"][0] ? ([o["xRange"][0], o["xRange"][1]] as const) : undefined;
  const edges = obj(o["edges"]);
  const temporal = xCol?.temporal === true;
  return {
    x: numbers(t, xKey),
    series: specs.slice(0, 8).map((s, i) => ({ label: s.label, token: seriesToken(i, s.color), values: numbers(t, s.column), fill: s.fill === true, dash: dashOf(s), note: s.note })),
    xLabel: typeof o["xLabel"] === "string" ? o["xLabel"] : "",
    yLabel: typeof o["yLabel"] === "string" ? o["yLabel"] : "",
    xFormat: fmtOpt(o["xFormat"]) ?? (temporal ? "date" : undefined),
    yFormat: fmtOpt(o["format"]),
    xRange: range,
    edges: { left: typeof edges["left"] === "string" ? edges["left"] : "", right: typeof edges["right"] === "string" ? edges["right"] : "" },
    xGuides: guidesOf(o["xGuides"]),
    guides: guidesOf(o["guides"]),
    lastTags: typeof o["lastTags"] === "boolean" ? o["lastTags"] : temporal,
    yMin: typeof o["yMin"] === "number" ? o["yMin"] : undefined,
    yMax: typeof o["yMax"] === "number" ? o["yMax"] : undefined,
  };
}

function lastFinite(vs: readonly number[]): number {
  for (let i = vs.length - 1; i >= 0; i -= 1) if (Number.isFinite(vs[i] ?? Number.NaN)) return vs[i] as number;
  return Number.NaN;
}

/** Line chart model (exported for the Table renderer's compact chart). */
export function lineModel(data: LineData, opts: { readonly compact?: boolean } = {}): { model: PlotModel; legend: LegendItem[] } {
  const n = data.x.length;
  const compact = opts.compact === true;
  let rect: Rect = { x: 0, y: 0, w: 0, h: 0 };
  let toY = (v: number): number => v;
  let xs: number[] = [];
  // Points inside the visible x range (hover/keyboard walk only these).
  let visibleIdx: number[] = [];
  const inRange = (v: number): boolean => data.xRange === undefined || (v >= data.xRange[0] - 1e-12 && v <= data.xRange[1] + 1e-12);
  const idxOf = (i: number): number => visibleIdx[i] ?? -1;
  const xText = (v: number): string => {
    if (data.xFormat === "date") {
      const d = new Date(v);
      return Number.isFinite(v) ? d.toISOString().slice(0, 10) : "—";
    }
    return fmtValue(v, data.xFormat);
  };

  const model: PlotModel = {
    count: () => visibleIdx.length || data.x.filter((v) => inRange(v)).length,
    key: () => undefined,
    tip: (i) => {
      const k = idxOf(i);
      const head = `${data.xLabel !== "" ? `${data.xLabel} ` : ""}${xText(data.x[k] ?? Number.NaN)}`;
      return [head, ...data.series.map((s) => `${s.label} ${fmtValue(s.values[k] ?? Number.NaN, data.yFormat)}`)].join(" · ");
    },
    anchor: (i) => {
      const k = idxOf(i);
      const s0 = data.series[0];
      const y = s0 !== undefined && Number.isFinite(s0.values[k] ?? Number.NaN) ? toY(s0.values[k] as number) : rect.y;
      return { x: xs[k] ?? 0, y: Math.max(rect.y, y - 8) };
    },
    legend: (active) => {
      const k = active >= 0 ? idxOf(active) : -1;
      return data.series.map((s) => {
        if (k >= 0) return fmtValue(s.values[k] ?? Number.NaN, data.yFormat);
        if (s.note !== undefined) return s.note;
        return data.xFormat === "date" ? fmtValue(lastFinite(s.values), data.yFormat) : "";
      });
    },
    hit: (x, y) => {
      if (visibleIdx.length === 0 || x < rect.x - 4 || x > rect.x + rect.w + 4 || y < rect.y - 4 || y > rect.y + rect.h + 4) return -1;
      let best = -1;
      let dist = Number.POSITIVE_INFINITY;
      visibleIdx.forEach((k, i) => {
        const dd = Math.abs((xs[k] ?? 0) - x);
        if (dd < dist) {
          dist = dd;
          best = i;
        }
      });
      return best;
    },
    paint(ctx, size, st) {
      xs = [];
      visibleIdx = [];
      if (n < 2 || data.series.length === 0) {
        ctx.font = font("--fs-label");
        ctx.fillStyle = readToken("--text-faint");
        ctx.textAlign = "center";
        ctx.textBaseline = "middle";
        ctx.fillText("No data", size.w / 2, size.h / 2);
        return;
      }
      for (let i = 0; i < n; i += 1) if (Number.isFinite(data.x[i] ?? Number.NaN) && inRange(data.x[i] as number)) visibleIdx.push(i);
      let lo = Number.POSITIVE_INFINITY;
      let hi = Number.NEGATIVE_INFINITY;
      for (const s of data.series)
        for (const k of visibleIdx) {
          const v = s.values[k] ?? Number.NaN;
          if (Number.isFinite(v)) {
            lo = Math.min(lo, v);
            hi = Math.max(hi, v);
          }
        }
      for (const g of data.guides) {
        lo = Math.min(lo, g.value);
        hi = Math.max(hi, g.value);
      }
      if (data.series.some((s) => s.fill)) lo = Math.min(lo, 0);
      if (data.yMin !== undefined) lo = data.yMin;
      if (data.yMax !== undefined) hi = data.yMax;
      const yTicks = niceTicks(lo, hi, Math.max(2, Math.floor(size.h / (compact ? 30 : 40))));
      const yMin = data.yMin ?? yTicks[0] ?? lo;
      const yMax = data.yMax ?? yTicks[yTicks.length - 1] ?? hi;
      const shownTicks = yTicks.filter((t) => t >= yMin - 1e-9 && t <= yMax + 1e-9);
      let xMin = data.xRange?.[0] ?? Number.POSITIVE_INFINITY;
      let xMax = data.xRange?.[1] ?? Number.NEGATIVE_INFINITY;
      if (data.xRange === undefined)
        for (const k of visibleIdx) {
          const v = data.x[k] as number;
          xMin = Math.min(xMin, v);
          xMax = Math.max(xMax, v);
        }
      const left = yGutter(ctx, shownTicks, data.yFormat);
      // Right gutter for last-value tags.
      ctx.font = font("--fs-micro", 500);
      let tagW = 0;
      if (data.lastTags) for (const s of data.series) tagW = Math.max(tagW, ctx.measureText(fmtValue(lastFinite(s.values), data.yFormat)).width + 12);
      const top = data.yLabel !== "" || data.edges.left !== "" || data.edges.right !== "" || data.xGuides.length > 0 ? 18 : 8;
      const bottom = data.xLabel !== "" && !compact ? 30 : 20;
      rect = { x: left, y: top, w: Math.max(10, size.w - left - 12 - tagW), h: Math.max(10, size.h - top - bottom) };
      const r = rect;
      const toX = (v: number): number => r.x + ((v - xMin) / (xMax - xMin || 1)) * r.w;
      toY = (v: number): number => r.y + r.h - ((v - yMin) / (yMax - yMin || 1)) * r.h;
      paintYAxis(ctx, r, shownTicks, toY, data.yFormat);
      axisTitle(ctx, data.yLabel, 2, 3);
      // X ticks (labels only; the vertical grid stays off for a recessive frame).
      const xTicks =
        data.xFormat === "date"
          ? dateTicks(xMin, xMax, Math.max(2, Math.floor(r.w / 70)))
          : niceTicks(xMin, xMax, Math.max(2, Math.floor(r.w / 80))).filter((v) => v >= xMin - 1e-12 && v <= xMax + 1e-12);
      const xStep = xTicks.length > 1 ? Math.abs((xTicks[1] ?? 0) - (xTicks[0] ?? 0)) : undefined;
      ctx.font = font("--fs-micro");
      ctx.fillStyle = readToken("--text-faint");
      ctx.textAlign = "center";
      ctx.textBaseline = "top";
      for (const t of xTicks) {
        const tx = toX(t);
        ctx.strokeStyle = readToken("--line-soft");
        ctx.beginPath();
        ctx.moveTo(Math.round(tx) + 0.5, r.y + r.h);
        ctx.lineTo(Math.round(tx) + 0.5, r.y + r.h + 3);
        ctx.stroke();
        ctx.fillText(fmtValue(t, data.xFormat, xStep), tx, r.y + r.h + 5);
      }
      if (!compact) axisTitle(ctx, data.xLabel, r.x + r.w, r.y + r.h + 18, "right");
      // Zero line on a signed x (e.g. returns).
      if (data.xFormat !== "date" && xMin < 0 && xMax > 0) {
        const zx = Math.round(toX(0)) + 0.5;
        ctx.strokeStyle = readToken("--line");
        ctx.beginPath();
        ctx.moveTo(zx, r.y);
        ctx.lineTo(zx, r.y + r.h);
        ctx.stroke();
      }
      xs = data.x.map(toX);
      const base = toY(Math.max(yMin, 0));
      ctx.save();
      ctx.beginPath();
      ctx.rect(r.x, r.y - 2, r.w, r.h + 4);
      ctx.clip();
      for (const s of data.series) {
        const c = parseColor(readToken(s.token));
        const trace = (): { first: number; last: number } => {
          ctx.beginPath();
          let started = false;
          let first = -1;
          let last = -1;
          for (const i of visibleIdx) {
            const v = s.values[i] ?? Number.NaN;
            if (!Number.isFinite(v)) {
              started = false;
              continue;
            }
            const px = xs[i] ?? 0;
            const py = toY(v);
            if (!started) ctx.moveTo(px, py);
            else ctx.lineTo(px, py);
            if (first < 0) first = i;
            last = i;
            started = true;
          }
          return { first, last };
        };
        if (s.fill) {
          const { first, last } = trace();
          if (first >= 0) {
            ctx.lineTo(xs[last] ?? r.x + r.w, base);
            ctx.lineTo(xs[first] ?? r.x, base);
            ctx.closePath();
            // Area fill fading to transparent (canvas-only gradient allowed by the design system).
            const g = ctx.createLinearGradient(0, r.y, 0, base);
            g.addColorStop(0, cssColor(c, 0.22));
            g.addColorStop(1, cssColor(c, 0));
            ctx.fillStyle = g;
            ctx.fill();
          }
        }
        trace();
        ctx.save();
        ctx.lineJoin = "round";
        ctx.lineWidth = compact ? 1.5 : 2;
        ctx.strokeStyle = cssColor(c);
        ctx.setLineDash(dashPattern(s.dash));
        ctx.stroke();
        ctx.restore();
      }
      ctx.restore();
      // Horizontal guides (labelled in place, right-aligned above the line).
      for (const g of data.guides) {
        if (g.value < yMin || g.value > yMax) continue;
        const gy = Math.round(toY(g.value)) + 0.5;
        ctx.save();
        ctx.setLineDash([4, 3]);
        ctx.strokeStyle = readToken(g.tone === "accent" ? "--accent-line" : "--text-faint");
        ctx.beginPath();
        ctx.moveTo(r.x, gy);
        ctx.lineTo(r.x + r.w, gy);
        ctx.stroke();
        ctx.restore();
        if (g.label !== "") {
          ctx.font = font("--fs-micro");
          ctx.fillStyle = readToken("--text-muted");
          ctx.textAlign = "left";
          ctx.textBaseline = "bottom";
          ctx.fillText(g.label, r.x + 4, gy - 2);
        }
      }
      // Vertical guides (benchmark, mean …) with their labels staggered along the top edge.
      const placed: { x0: number; x1: number; row: number }[] = [];
      for (const g of data.xGuides) {
        if (g.value < xMin || g.value > xMax) continue;
        const gx = Math.round(toX(g.value)) + 0.5;
        const tone = g.tone === "accent" ? "--accent" : "--text-muted";
        ctx.save();
        ctx.setLineDash([4, 3]);
        ctx.strokeStyle = readToken(g.tone === "accent" ? "--accent-line" : "--line-strong");
        ctx.beginPath();
        ctx.moveTo(gx, r.y);
        ctx.lineTo(gx, r.y + r.h);
        ctx.stroke();
        ctx.restore();
        if (g.label === "") continue;
        ctx.font = font("--fs-micro", 500);
        const text = g.label;
        const tw = ctx.measureText(text).width;
        const right = gx + 4 + tw <= r.x + r.w;
        const x0 = right ? gx + 4 : gx - 4 - tw;
        let row = 0;
        while (placed.some((p) => p.row === row && !(x0 + tw < p.x0 || x0 > p.x1))) row += 1;
        placed.push({ x0, x1: x0 + tw, row });
        ctx.fillStyle = readToken(tone);
        ctx.textAlign = "left";
        ctx.textBaseline = "top";
        ctx.fillText(text, x0, r.y + 2 + row * 12);
      }
      // Overflow notes at the clipped edges.
      ctx.font = font("--fs-micro");
      ctx.fillStyle = readToken("--text-faint");
      ctx.textBaseline = "bottom";
      if (data.edges.left !== "") {
        ctx.textAlign = "left";
        ctx.fillText(`‹ ${data.edges.left}`, r.x, r.y - 4);
      }
      if (data.edges.right !== "") {
        ctx.textAlign = "right";
        ctx.fillText(`${data.edges.right} ›`, r.x + r.w, r.y - 4);
      }
      // Last-value tags on the y axis (right gutter), nudged apart.
      if (data.lastTags) {
        const lastY = data.series.map((s) => toY(lastFinite(s.values)));
        const ys = spread(lastY, 15, r.y + 7, r.y + r.h - 7);
        data.series.forEach((s, k) => {
          const v = lastFinite(s.values);
          if (!Number.isFinite(v)) return;
          valueTag(ctx, fmtValue(v, data.yFormat), r.x + r.w + 4, ys[k] ?? 0, { bg: s.token, fg: "--bg" });
        });
      }
      const active = st.hover >= 0 ? st.hover : st.focused ? st.focus : -1;
      const k = idxOf(active);
      if (active >= 0 && k >= 0) {
        const ax = Math.round(xs[k] ?? 0) + 0.5;
        ctx.strokeStyle = readToken(st.hover >= 0 ? "--line-strong" : "--accent-line");
        ctx.lineWidth = 1;
        ctx.beginPath();
        ctx.moveTo(ax, r.y);
        ctx.lineTo(ax, r.y + r.h);
        ctx.stroke();
        for (const s of data.series) {
          const v = s.values[k] ?? Number.NaN;
          if (!Number.isFinite(v)) continue;
          ctx.beginPath();
          ctx.arc(ax, toY(v), 3.5, 0, Math.PI * 2);
          ctx.fillStyle = readToken(s.token);
          ctx.fill();
          ctx.lineWidth = 2;
          ctx.strokeStyle = readToken("--bg");
          ctx.stroke();
        }
        // Crosshair x label on the axis.
        valueTag(ctx, xText(data.x[k] ?? Number.NaN), ax, r.y + r.h + 10, { bg: "--surface-3", fg: "--text", align: "center", border: "--line-strong" });
      }
    },
  };
  return { model, legend: data.series.map((s) => ({ label: s.label, token: s.token, dash: s.dash })) };
}

export const LINE_RENDERER: OutputRenderer = {
  kind: "Line",
  render(container, arrow, options) {
    const first = lineModel(lineData(arrow, options));
    const chart = mountCanvasChart(container, { kind: "line", label: "Line chart" }, first.model, first.legend);
    return {
      update(buf) {
        const next = lineModel(lineData(buf, options));
        chart.setModel(next.model, next.legend);
      },
      setVisible: (v) => chart.setVisible(v),
      dispose: () => chart.dispose(),
    };
  },
};
