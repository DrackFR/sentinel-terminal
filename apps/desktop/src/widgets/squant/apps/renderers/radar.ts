// `Radar` renderer (SPEC-0016 §4.5): Canvas 2D radar, ≤ 12 axes × ≤ 8 series. Arrow shape: `axis`
// (Utf8) + one numeric column per series. Options: `series: [{ column, label, color?, dashed? }]`,
// `min?`, `max?` (default 0 … nice max), `format`. Hover/arrow keys walk the axes.
import { readToken } from "../../../../ui";
import { decodeArrow, numbers, renderOptions, strings } from "../../shared/arrow";
import type { OutputRenderer } from "../contracts";
import { type LegendItem, type PlotModel, type ValueFormat, cssColor, fitText, fmtValue, font, mountCanvasChart, niceTicks, parseColor, seriesOpts, seriesToken } from "./canvas";

interface RadarData {
  readonly axes: readonly string[];
  readonly series: readonly { readonly label: string; readonly token: `--${string}`; readonly values: readonly number[]; readonly dashed: boolean }[];
  readonly min: number | undefined;
  readonly max: number | undefined;
  readonly format: ValueFormat | undefined;
}

function parse(buf: ArrayBuffer, base: Readonly<Record<string, unknown>>): RadarData {
  const t = decodeArrow(buf);
  const o = { ...base, ...renderOptions(t.metadata) };
  const axisCol = t.columns.find((c) => c.name === "axis") ?? t.columns.find((c) => !c.numeric);
  let specs = seriesOpts(o["series"]).filter((s) => t.columns.some((c) => c.name === s.column && c.numeric));
  if (specs.length === 0) specs = t.columns.filter((c) => c.numeric).map((c) => ({ column: c.name, label: c.name.replace(/_/g, " ") }));
  const fmt = o["format"];
  return {
    axes: (axisCol !== undefined ? strings(t, axisCol.name) : []).slice(0, 12),
    series: specs.slice(0, 8).map((s, i) => ({ label: s.label, token: seriesToken(i, s.color), values: numbers(t, s.column).slice(0, 12), dashed: s.dashed === true })),
    min: typeof o["min"] === "number" ? o["min"] : undefined,
    max: typeof o["max"] === "number" ? o["max"] : undefined,
    format: fmt === "pct" || fmt === "num0" || fmt === "num1" || fmt === "num2" ? fmt : undefined,
  };
}

function radarModel(data: RadarData): { model: PlotModel; legend: LegendItem[] } {
  const n = data.axes.length;
  let cx = 0;
  let cy = 0;
  let radius = 0;
  const angle = (i: number): number => -Math.PI / 2 + (i / Math.max(1, n)) * Math.PI * 2;

  const model: PlotModel = {
    count: () => n,
    key: () => undefined,
    tip: (i) => [data.axes[i] ?? "", ...data.series.map((s) => `${s.label} ${fmtValue(s.values[i] ?? Number.NaN, data.format)}`)].join(" · "),
    anchor: (i) => ({ x: cx + Math.cos(angle(i)) * radius, y: cy + Math.sin(angle(i)) * radius + 4 }),
    hit: (x, y) => {
      if (n < 3) return -1;
      const dx = x - cx;
      const dy = y - cy;
      if (Math.hypot(dx, dy) > radius + 28) return -1;
      let a = Math.atan2(dy, dx) + Math.PI / 2;
      if (a < 0) a += Math.PI * 2;
      return Math.round((a / (Math.PI * 2)) * n) % n;
    },
    paint(ctx, size, st) {
      if (n < 3 || data.series.length === 0) {
        ctx.font = font("--fs-label");
        ctx.fillStyle = readToken("--text-faint");
        ctx.textAlign = "center";
        ctx.textBaseline = "middle";
        ctx.fillText("No data", size.w / 2, size.h / 2);
        return;
      }
      let hi = Number.NEGATIVE_INFINITY;
      let lo = Number.POSITIVE_INFINITY;
      for (const s of data.series)
        for (const v of s.values)
          if (Number.isFinite(v)) {
            hi = Math.max(hi, v);
            lo = Math.min(lo, v);
          }
      const vMin = data.min ?? Math.min(0, lo);
      const ticks = niceTicks(vMin, data.max ?? hi, 4);
      const vMax = data.max ?? ticks[ticks.length - 1] ?? hi;
      const ringValues = (data.max !== undefined ? niceTicks(vMin, vMax, 4).filter((v) => v > vMin && v <= vMax + 1e-9) : ticks.filter((v) => v > vMin)).slice(-5);
      ctx.font = font("--fs-micro");
      let labelW = 0;
      for (const a of data.axes) labelW = Math.max(labelW, ctx.measureText(a).width);
      const sidePad = Math.min(Math.max(labelW, 30) + 10, size.w * 0.28);
      cx = size.w / 2;
      cy = size.h / 2 + 2;
      radius = Math.max(10, Math.min(size.w / 2 - sidePad, size.h / 2 - 18));
      const toR = (v: number): number => ((Math.max(vMin, Math.min(vMax, v)) - vMin) / (vMax - vMin || 1)) * radius;
      // Grid: concentric polygons and spokes on --line-soft.
      ctx.lineWidth = 1;
      ctx.strokeStyle = readToken("--line-soft");
      for (const rv of ringValues) {
        const rr = toR(rv);
        ctx.beginPath();
        for (let i = 0; i <= n; i += 1) {
          const px = cx + Math.cos(angle(i)) * rr;
          const py = cy + Math.sin(angle(i)) * rr;
          if (i === 0) ctx.moveTo(px, py);
          else ctx.lineTo(px, py);
        }
        ctx.stroke();
      }
      for (let i = 0; i < n; i += 1) {
        ctx.strokeStyle = readToken(st.hover === i || (st.focused && st.focus === i) ? "--line-strong" : "--line-soft");
        ctx.beginPath();
        ctx.moveTo(cx, cy);
        ctx.lineTo(cx + Math.cos(angle(i)) * radius, cy + Math.sin(angle(i)) * radius);
        ctx.stroke();
      }
      // Ring values beside the first spoke (the outermost ring is implied by the frame).
      ctx.fillStyle = readToken("--text-ghost");
      ctx.textAlign = "right";
      ctx.textBaseline = "middle";
      const step = ringValues.length > 1 ? Math.abs((ringValues[1] ?? 0) - (ringValues[0] ?? 0)) : undefined;
      for (const rv of ringValues.slice(0, -1)) ctx.fillText(fmtValue(rv, data.format, step), cx - 4, cy - toR(rv));
      // Series polygons.
      for (const s of data.series) {
        const c = parseColor(readToken(s.token));
        ctx.beginPath();
        for (let i = 0; i <= n; i += 1) {
          const v = s.values[i % n] ?? vMin;
          const rr = toR(Number.isFinite(v) ? v : vMin);
          const px = cx + Math.cos(angle(i)) * rr;
          const py = cy + Math.sin(angle(i)) * rr;
          if (i === 0) ctx.moveTo(px, py);
          else ctx.lineTo(px, py);
        }
        ctx.closePath();
        ctx.fillStyle = cssColor(c, 0.12);
        ctx.fill();
        ctx.save();
        ctx.lineWidth = 2;
        ctx.lineJoin = "round";
        ctx.strokeStyle = cssColor(c);
        if (s.dashed) ctx.setLineDash([5, 4]);
        ctx.stroke();
        ctx.restore();
      }
      const active = st.hover >= 0 ? st.hover : st.focused ? st.focus : -1;
      if (active >= 0) {
        for (const s of data.series) {
          const v = s.values[active] ?? Number.NaN;
          if (!Number.isFinite(v)) continue;
          const rr = toR(v);
          ctx.beginPath();
          ctx.arc(cx + Math.cos(angle(active)) * rr, cy + Math.sin(angle(active)) * rr, 3.5, 0, Math.PI * 2);
          ctx.fillStyle = readToken(s.token);
          ctx.fill();
          ctx.lineWidth = 2;
          ctx.strokeStyle = readToken("--bg");
          ctx.stroke();
        }
      }
      // Axis labels.
      ctx.font = font("--fs-micro");
      for (let i = 0; i < n; i += 1) {
        const a = angle(i);
        const cos = Math.cos(a);
        const sin = Math.sin(a);
        ctx.textAlign = Math.abs(cos) < 0.2 ? "center" : cos > 0 ? "left" : "right";
        ctx.textBaseline = Math.abs(sin) < 0.2 ? "middle" : sin > 0 ? "top" : "bottom";
        ctx.fillStyle = readToken(i === active ? "--text" : "--text-muted");
        const room = Math.abs(cos) < 0.2 ? size.w * 0.4 : cos > 0 ? size.w - (cx + cos * (radius + 6)) - 2 : cx + cos * (radius + 6) - 2;
        ctx.fillText(fitText(ctx, data.axes[i] ?? "", room), cx + cos * (radius + 6), cy + sin * (radius + 6));
      }
    },
  };
  return { model, legend: data.series.map((s) => ({ label: s.label, token: s.token, dashed: s.dashed })) };
}

export const RADAR_RENDERER: OutputRenderer = {
  kind: "Radar",
  render(container, arrow, options) {
    const first = radarModel(parse(arrow, options));
    const chart = mountCanvasChart(container, { kind: "radar", label: "Radar chart" }, first.model, first.legend);
    return {
      update(buf) {
        const next = radarModel(parse(buf, options));
        chart.setModel(next.model, next.legend);
      },
      setVisible: (v) => chart.setVisible(v),
      dispose: () => chart.dispose(),
    };
  },
};
