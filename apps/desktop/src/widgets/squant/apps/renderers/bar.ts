// `Bar` renderer (SPEC-0016 §4.5): categorical Canvas 2D bars, grouped or stacked, vertical or
// horizontal. Arrow shape: `category` (Utf8) + one numeric column per series. Options:
// `series: [{ column, label, color? }]` (default: every numeric column), `mode: "grouped" |
// "stacked"`, `signed: true` (one series coloured by sign with --up/--down), `highlight:
// "<category>"` (accent bar, others neutral), `horizontal`, `format` (value format), `guides:
// [{ value, label }]` (dashed reference lines, e.g. a benchmark). Click/Enter selects the category.
import { readToken } from "../../../../ui";
import { decodeArrow, renderOptions, strings } from "../../shared/arrow";
import type { OutputRenderer } from "../contracts";
import {
  type LegendItem,
  type PlotModel,
  type Rect,
  type ValueFormat,
  fitText,
  fmtValue,
  focusRing,
  font,
  mountCanvasChart,
  niceTicks,
  obj,
  paintYAxis,
  seriesOpts,
  seriesToken,
  yGutter,
} from "./canvas";

interface BarData {
  readonly categories: readonly string[];
  readonly series: readonly { readonly label: string; readonly token: `--${string}`; readonly values: readonly number[] }[];
  readonly stacked: boolean;
  readonly signed: boolean;
  readonly highlight: string | undefined;
  readonly selected: string | undefined;
  readonly horizontal: boolean;
  readonly format: ValueFormat | undefined;
  readonly guides: readonly { readonly value: number; readonly label: string }[];
}

const FORMATS = new Set(["pct", "pct1", "num", "num0", "num1", "num2", "int"]);

function parse(buf: ArrayBuffer, base: Readonly<Record<string, unknown>>): BarData {
  const t = decodeArrow(buf);
  const o = { ...base, ...renderOptions(t.metadata) };
  if (base["selected"] !== undefined) o["selected"] = base["selected"];
  const catCol = t.columns.find((c) => c.name === "category") ?? t.columns.find((c) => !c.numeric);
  const categories = catCol !== undefined ? strings(t, catCol.name) : [];
  let specs = seriesOpts(o["series"]).filter((s) => t.columns.some((c) => c.name === s.column && c.numeric));
  if (specs.length === 0) specs = t.columns.filter((c) => c.numeric && c !== catCol).map((c) => ({ column: c.name, label: c.name.replace(/_/g, " ") }));
  const series = specs.slice(0, 8).map((s, i) => ({
    label: s.label,
    token: seriesToken(i, s.color),
    values: (t.columns.find((c) => c.name === s.column)?.values ?? []).map((v) => (typeof v === "number" ? v : Number.NaN)),
  }));
  const guides = Array.isArray(o["guides"])
    ? (o["guides"] as unknown[]).map(obj).filter((g) => typeof g["value"] === "number").map((g) => ({ value: g["value"] as number, label: typeof g["label"] === "string" ? g["label"] : "" }))
    : [];
  return {
    categories,
    series,
    stacked: o["mode"] === "stacked",
    signed: o["signed"] === true,
    highlight: typeof o["highlight"] === "string" ? o["highlight"] : undefined,
    selected: typeof o["selected"] === "string" ? o["selected"] : undefined,
    horizontal: o["horizontal"] === true,
    format: typeof o["format"] === "string" && FORMATS.has(o["format"]) ? (o["format"] as ValueFormat) : undefined,
    guides,
  };
}

interface Box {
  x: number;
  y: number;
  w: number;
  h: number;
}

function barModel(data: BarData): { model: PlotModel; legend: LegendItem[] } {
  const n = data.categories.length;
  const k = data.series.length;
  let bands: Box[] = [];
  let rect: Rect = { x: 0, y: 0, w: 0, h: 0 };

  const domain = (): [number, number] => {
    let lo = 0;
    let hi = 0;
    for (let i = 0; i < n; i += 1) {
      let pos = 0;
      let neg = 0;
      for (const s of data.series) {
        const v = s.values[i] ?? Number.NaN;
        if (!Number.isFinite(v)) continue;
        if (data.stacked) {
          if (v >= 0) pos += v;
          else neg += v;
        } else {
          lo = Math.min(lo, v);
          hi = Math.max(hi, v);
        }
      }
      if (data.stacked) {
        lo = Math.min(lo, neg);
        hi = Math.max(hi, pos);
      }
    }
    for (const g of data.guides) {
      lo = Math.min(lo, g.value);
      hi = Math.max(hi, g.value);
    }
    return [lo, hi];
  };

  const fillFor = (si: number, ci: number, v: number): `--${string}` => {
    const cat = data.categories[ci];
    if (data.highlight !== undefined) return cat === data.highlight ? "--accent" : "--text-faint";
    if (data.signed && k === 1) return v < 0 ? "--down" : "--up";
    return data.series[si]?.token ?? "--series-1";
  };

  const tip = (i: number): string => {
    const cat = data.categories[i] ?? "";
    const parts = data.series.map((s) => `${k > 1 ? `${s.label} ` : ""}${fmtValue(s.values[i] ?? Number.NaN, data.format)}`);
    return `${cat} · ${parts.join(" · ")}`;
  };

  const model: PlotModel = {
    count: () => n,
    key: (i) => data.categories[i],
    tip,
    anchor: (i) => {
      const b = bands[i];
      if (b === undefined) return { x: 0, y: 0 };
      return data.horizontal ? { x: b.x + b.w * 0.6, y: b.y + b.h } : { x: b.x + b.w / 2, y: rect.y + 4 };
    },
    hit: (x, y) => bands.findIndex((b) => x >= b.x && x < b.x + b.w && y >= b.y && y < b.y + b.h),
    paint(ctx, size, st) {
      if (n === 0 || k === 0) {
        bands = [];
        ctx.font = font("--fs-label");
        ctx.fillStyle = readToken("--text-faint");
        ctx.textAlign = "center";
        ctx.textBaseline = "middle";
        ctx.fillText("No data", size.w / 2, size.h / 2);
        return;
      }
      const [lo, hi] = domain();
      const ticks = niceTicks(lo, hi, data.horizontal ? Math.max(2, Math.floor(size.w / 90)) : Math.max(2, Math.floor(size.h / 40)));
      const vMin = ticks[0] ?? lo;
      const vMax = ticks[ticks.length - 1] ?? hi;
      const span = vMax - vMin || 1;
      ctx.font = font("--fs-micro");
      if (!data.horizontal) {
        const left = yGutter(ctx, ticks, data.format);
        rect = { x: left, y: 8, w: Math.max(10, size.w - left - 8), h: Math.max(10, size.h - 8 - 20) };
      } else {
        let labelW = 0;
        for (const c of data.categories) labelW = Math.max(labelW, ctx.measureText(c).width);
        const left = Math.min(Math.ceil(labelW) + 10, Math.floor(size.w * 0.35));
        rect = { x: left, y: 6, w: Math.max(10, size.w - left - 16), h: Math.max(10, size.h - 6 - 18) };
      }
      const r = rect;
      const toV = data.horizontal ? (v: number): number => r.x + ((v - vMin) / span) * r.w : (v: number): number => r.y + r.h - ((v - vMin) / span) * r.h;
      // Value grid.
      if (!data.horizontal) paintYAxis(ctx, r, ticks, toV, data.format);
      else {
        const step = ticks.length > 1 ? Math.abs((ticks[1] ?? 0) - (ticks[0] ?? 0)) : undefined;
        ctx.textAlign = "center";
        ctx.textBaseline = "top";
        for (const t of ticks) {
          const x = Math.round(toV(t)) + 0.5;
          ctx.strokeStyle = readToken(t === 0 ? "--line" : "--line-soft");
          ctx.lineWidth = 1;
          ctx.beginPath();
          ctx.moveTo(x, r.y);
          ctx.lineTo(x, r.y + r.h);
          ctx.stroke();
          ctx.fillStyle = readToken("--text-faint");
          ctx.fillText(fmtValue(t, data.format, step), x, r.y + r.h + 5);
        }
      }
      const bandLen = (data.horizontal ? r.h : r.w) / n;
      const gap = k > 1 && !data.stacked ? 2 : 0;
      // Thin marks: each bar at most 56px, the group centred in its band.
      const per = data.stacked ? 1 : k;
      const barLen = Math.max(1, Math.min(56, (bandLen * (n > 12 ? 0.82 : 0.7) - gap * (per - 1)) / per));
      const groupLen = barLen * per + gap * (per - 1);
      bands = [];
      const zero = toV(Math.max(vMin, Math.min(vMax, 0)));
      for (let i = 0; i < n; i += 1) {
        const b0 = (data.horizontal ? r.y : r.x) + i * bandLen;
        bands.push(data.horizontal ? { x: r.x, y: b0, w: r.w, h: bandLen } : { x: b0, y: r.y, w: bandLen, h: r.h });
        const cat = data.categories[i];
        const marked = cat !== undefined && cat === data.selected;
        if (st.hover === i || marked) {
          ctx.fillStyle = readToken(marked ? "--accent-dim" : "--glass");
          const b = bands[i] as Box;
          ctx.fillRect(b.x, b.y, b.w, b.h);
        }
        let pos = 0;
        let neg = 0;
        data.series.forEach((s, si) => {
          const v = s.values[i] ?? Number.NaN;
          if (!Number.isFinite(v)) return;
          let from = 0;
          let to = v;
          if (data.stacked) {
            from = v >= 0 ? pos : neg;
            to = from + v;
            if (v >= 0) pos = to;
            else neg = to;
          }
          const p0 = toV(from);
          const p1 = toV(to);
          const start = b0 + (bandLen - groupLen) / 2 + (data.stacked ? 0 : si * (barLen + gap));
          ctx.fillStyle = readToken(fillFor(si, i, v));
          const lo2 = Math.min(p0, p1);
          let len = Math.abs(p1 - p0);
          if (len < 1 && v !== 0) len = 1;
          if (data.horizontal) ctx.fillRect(Math.round(lo2), Math.round(start), Math.round(len) || 1, Math.max(1, Math.round(barLen)));
          else ctx.fillRect(Math.round(start), Math.round(lo2), Math.max(1, Math.round(barLen)), Math.round(len) || 1);
          // 1px surface spacer between stacked segments.
          if (data.stacked && si > 0) {
            ctx.fillStyle = readToken("--bg");
            if (data.horizontal) ctx.fillRect(Math.round(p0) - (v < 0 ? 1 : 0), Math.round(start), 1, Math.round(barLen));
            else ctx.fillRect(Math.round(start), Math.round(p0) - (v < 0 ? 0 : 1), Math.round(barLen), 1);
          }
        });
        if (st.focused && st.focus === i) {
          const b = bands[i] as Box;
          focusRing(ctx, b.x + 1, b.y + 1, b.w - 2, b.h - 2);
        }
      }
      // Zero baseline.
      ctx.strokeStyle = readToken("--line-strong");
      ctx.lineWidth = 1;
      ctx.beginPath();
      if (data.horizontal) {
        ctx.moveTo(Math.round(zero) + 0.5, r.y);
        ctx.lineTo(Math.round(zero) + 0.5, r.y + r.h);
      } else {
        ctx.moveTo(r.x, Math.round(zero) + 0.5);
        ctx.lineTo(r.x + r.w, Math.round(zero) + 0.5);
      }
      ctx.stroke();
      // Guides.
      for (const g of data.guides) {
        const p = Math.round(toV(g.value)) + 0.5;
        ctx.save();
        ctx.setLineDash([4, 3]);
        ctx.strokeStyle = readToken("--text-muted");
        ctx.beginPath();
        if (data.horizontal) {
          ctx.moveTo(p, r.y);
          ctx.lineTo(p, r.y + r.h);
        } else {
          ctx.moveTo(r.x, p);
          ctx.lineTo(r.x + r.w, p);
        }
        ctx.stroke();
        ctx.restore();
        if (g.label !== "") {
          ctx.font = font("--fs-micro");
          ctx.fillStyle = readToken("--text-muted");
          const text = `${g.label} ${fmtValue(g.value, data.format)}`;
          if (data.horizontal) {
            ctx.textAlign = "left";
            ctx.textBaseline = "top";
            ctx.fillText(text, Math.min(p + 4, r.x + r.w - ctx.measureText(text).width), r.y);
          } else {
            ctx.textAlign = "right";
            ctx.textBaseline = "bottom";
            ctx.fillText(text, r.x + r.w, p - 3);
          }
        }
      }
      // Category labels.
      ctx.font = font("--fs-micro");
      ctx.fillStyle = readToken("--text-muted");
      if (data.horizontal) {
        ctx.textAlign = "right";
        ctx.textBaseline = "middle";
        const every = Math.max(1, Math.ceil(12 / bandLen));
        data.categories.forEach((c, i) => {
          if (i % every !== 0) return;
          ctx.fillText(fitText(ctx, c, r.x - 8), r.x - 6, r.y + (i + 0.5) * bandLen);
        });
      } else {
        ctx.textAlign = "center";
        ctx.textBaseline = "top";
        let widest = 0;
        for (const c of data.categories) widest = Math.max(widest, ctx.measureText(c).width);
        const every = Math.max(1, Math.ceil((Math.min(widest, 90) + 8) / bandLen));
        data.categories.forEach((c, i) => {
          if (i % every !== 0) return;
          ctx.fillText(fitText(ctx, c, bandLen * every - 6), r.x + (i + 0.5) * bandLen, r.y + r.h + 5);
        });
      }
    },
  };
  const legend: LegendItem[] = data.highlight !== undefined || (data.signed && k === 1) ? [] : data.series.map((s) => ({ label: s.label, token: s.token, shape: "block" as const }));
  return { model, legend };
}

export const BAR_RENDERER: OutputRenderer = {
  kind: "Bar",
  render(container, arrow, options, onSelect) {
    const first = barModel(parse(arrow, options));
    const chart = mountCanvasChart(container, { kind: "bar", label: "Bar chart", onSelect: onSelect === undefined ? undefined : (key) => onSelect({ key }) }, first.model, first.legend);
    return {
      update(buf) {
        const next = barModel(parse(buf, options));
        chart.setModel(next.model, next.legend);
      },
      setVisible: (v) => chart.setVisible(v),
      dispose: () => chart.dispose(),
    };
  },
};
