// `Line` renderer (SPEC-0016 §4.5): Canvas 2D lines over a numeric x (≤ 8 series), e.g. a return
// distribution. Arrow shape: `x` (numeric) + one numeric column per series. Options: `series:
// [{ column, label, color?, fill?, dashed? }]` (default: every numeric column but x), `xLabel`,
// `xFormat` / `format` ("pct" | "num" …). Hover/arrow keys move a crosshair over x.
import { readToken } from "../../../../ui";
import { decodeArrow, numbers, renderOptions } from "../../shared/arrow";
import type { OutputRenderer } from "../contracts";
import {
  type LegendItem,
  type PlotModel,
  type Rect,
  type ValueFormat,
  cssColor,
  fmtValue,
  font,
  mountCanvasChart,
  niceTicks,
  paintYAxis,
  parseColor,
  seriesOpts,
  seriesToken,
  yGutter,
} from "./canvas";

interface LineSeries {
  readonly label: string;
  readonly token: `--${string}`;
  readonly values: readonly number[];
  readonly fill: boolean;
  readonly dashed: boolean;
}
interface LineData {
  readonly x: readonly number[];
  readonly series: readonly LineSeries[];
  readonly xLabel: string;
  readonly xFormat: ValueFormat | undefined;
  readonly yFormat: ValueFormat | undefined;
}

const fmtOpt = (v: unknown): ValueFormat | undefined => (v === "pct" || v === "pct1" || v === "num" || v === "num0" || v === "num1" || v === "num2" || v === "int" ? v : undefined);

function parse(buf: ArrayBuffer, base: Readonly<Record<string, unknown>>): LineData {
  const t = decodeArrow(buf);
  const o = { ...base, ...renderOptions(t.metadata) };
  const xName = t.columns.some((c) => c.name === "x") ? "x" : (t.columns.find((c) => c.numeric)?.name ?? "x");
  let specs = seriesOpts(o["series"]).filter((s) => t.columns.some((c) => c.name === s.column && c.numeric));
  if (specs.length === 0) specs = t.columns.filter((c) => c.numeric && c.name !== xName).map((c) => ({ column: c.name, label: c.name.replace(/_/g, " ") }));
  return {
    x: numbers(t, xName),
    series: specs.slice(0, 8).map((s, i) => ({ label: s.label, token: seriesToken(i, s.color), values: numbers(t, s.column), fill: s.fill === true, dashed: s.dashed === true })),
    xLabel: typeof o["xLabel"] === "string" ? o["xLabel"] : "",
    xFormat: fmtOpt(o["xFormat"]),
    yFormat: fmtOpt(o["format"]),
  };
}

function lineModel(data: LineData): { model: PlotModel; legend: LegendItem[] } {
  const n = data.x.length;
  let rect: Rect = { x: 0, y: 0, w: 0, h: 0 };
  let toX = (v: number): number => v;
  let toY = (v: number): number => v;
  let xs: number[] = [];

  const model: PlotModel = {
    count: () => n,
    key: () => undefined,
    tip: (i) => {
      const head = `${data.xLabel !== "" ? `${data.xLabel} ` : ""}${fmtValue(data.x[i] ?? Number.NaN, data.xFormat)}`;
      return [head, ...data.series.map((s) => `${s.label} ${fmtValue(s.values[i] ?? Number.NaN, data.yFormat)}`)].join(" · ");
    },
    anchor: (i) => ({ x: xs[i] ?? 0, y: rect.y + 2 }),
    hit: (x, y) => {
      if (n === 0 || x < rect.x - 4 || x > rect.x + rect.w + 4 || y < rect.y || y > rect.y + rect.h) return -1;
      let best = -1;
      let dist = Number.POSITIVE_INFINITY;
      for (let i = 0; i < xs.length; i += 1) {
        const dd = Math.abs((xs[i] ?? 0) - x);
        if (dd < dist) {
          dist = dd;
          best = i;
        }
      }
      return best;
    },
    paint(ctx, size, st) {
      xs = [];
      if (n < 2 || data.series.length === 0) {
        ctx.font = font("--fs-label");
        ctx.fillStyle = readToken("--text-faint");
        ctx.textAlign = "center";
        ctx.textBaseline = "middle";
        ctx.fillText("No data", size.w / 2, size.h / 2);
        return;
      }
      let lo = Number.POSITIVE_INFINITY;
      let hi = Number.NEGATIVE_INFINITY;
      for (const s of data.series)
        for (const v of s.values)
          if (Number.isFinite(v)) {
            lo = Math.min(lo, v);
            hi = Math.max(hi, v);
          }
      if (data.series.some((s) => s.fill)) lo = Math.min(lo, 0);
      const yTicks = niceTicks(lo, hi, Math.max(2, Math.floor(size.h / 36)));
      const yMin = yTicks[0] ?? lo;
      const yMax = yTicks[yTicks.length - 1] ?? hi;
      let xMin = Number.POSITIVE_INFINITY;
      let xMax = Number.NEGATIVE_INFINITY;
      for (const v of data.x)
        if (Number.isFinite(v)) {
          xMin = Math.min(xMin, v);
          xMax = Math.max(xMax, v);
        }
      const left = yGutter(ctx, yTicks, data.yFormat);
      rect = { x: left, y: 8, w: Math.max(10, size.w - left - 12), h: Math.max(10, size.h - 8 - 20) };
      const r = rect;
      toX = (v) => r.x + ((v - xMin) / (xMax - xMin || 1)) * r.w;
      toY = (v) => r.y + r.h - ((v - yMin) / (yMax - yMin || 1)) * r.h;
      paintYAxis(ctx, r, yTicks, toY, data.yFormat);
      // X ticks (labels only; vertical grid stays off for a recessive frame).
      const xTicks = niceTicks(xMin, xMax, Math.max(2, Math.floor(r.w / 80))).filter((v) => v >= xMin - 1e-12 && v <= xMax + 1e-12);
      const xStep = xTicks.length > 1 ? Math.abs((xTicks[1] ?? 0) - (xTicks[0] ?? 0)) : undefined;
      ctx.font = font("--fs-micro");
      ctx.fillStyle = readToken("--text-faint");
      ctx.textAlign = "center";
      ctx.textBaseline = "top";
      for (const t of xTicks) ctx.fillText(fmtValue(t, data.xFormat, xStep), toX(t), r.y + r.h + 5);
      xs = data.x.map(toX);
      const base = toY(Math.max(yMin, 0));
      for (const s of data.series) {
        const c = parseColor(readToken(s.token));
        const trace = (): void => {
          ctx.beginPath();
          let started = false;
          for (let i = 0; i < n; i += 1) {
            const v = s.values[i] ?? Number.NaN;
            if (!Number.isFinite(v)) {
              started = false;
              continue;
            }
            const px = xs[i] ?? 0;
            const py = toY(v);
            if (!started) ctx.moveTo(px, py);
            else ctx.lineTo(px, py);
            started = true;
          }
        };
        if (s.fill) {
          trace();
          ctx.lineTo(xs[n - 1] ?? r.x + r.w, base);
          ctx.lineTo(xs[0] ?? r.x, base);
          ctx.closePath();
          // Area fill fading to transparent (canvas-only gradient allowed by the design system).
          const g = ctx.createLinearGradient(0, r.y, 0, base);
          g.addColorStop(0, cssColor(c, 0.24));
          g.addColorStop(1, cssColor(c, 0));
          ctx.fillStyle = g;
          ctx.fill();
        }
        trace();
        ctx.save();
        ctx.lineJoin = "round";
        ctx.lineWidth = 2;
        ctx.strokeStyle = cssColor(c);
        if (s.dashed) ctx.setLineDash([5, 4]);
        ctx.stroke();
        ctx.restore();
      }
      const active = st.hover >= 0 ? st.hover : st.focused ? st.focus : -1;
      if (active >= 0 && active < n) {
        const ax = Math.round(xs[active] ?? 0) + 0.5;
        ctx.strokeStyle = readToken(st.hover >= 0 ? "--line-strong" : "--accent-line");
        ctx.lineWidth = 1;
        ctx.beginPath();
        ctx.moveTo(ax, r.y);
        ctx.lineTo(ax, r.y + r.h);
        ctx.stroke();
        for (const s of data.series) {
          const v = s.values[active] ?? Number.NaN;
          if (!Number.isFinite(v)) continue;
          ctx.beginPath();
          ctx.arc(ax, toY(v), 3.5, 0, Math.PI * 2);
          ctx.fillStyle = readToken(s.token);
          ctx.fill();
          ctx.lineWidth = 2;
          ctx.strokeStyle = readToken("--bg");
          ctx.stroke();
        }
      }
    },
  };
  return { model, legend: data.series.map((s) => ({ label: s.label, token: s.token, dashed: s.dashed })) };
}

export const LINE_RENDERER: OutputRenderer = {
  kind: "Line",
  render(container, arrow, options) {
    const first = lineModel(parse(arrow, options));
    const chart = mountCanvasChart(container, { kind: "line", label: "Line chart" }, first.model, first.legend);
    return {
      update(buf) {
        const next = lineModel(parse(buf, options));
        chart.setModel(next.model, next.legend);
      },
      setVisible: (v) => chart.setVisible(v),
      dispose: () => chart.dispose(),
    };
  },
};
