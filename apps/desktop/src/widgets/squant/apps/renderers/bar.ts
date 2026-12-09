// `Bar` renderer (SPEC-0016 §4.5): categorical Canvas 2D bars, grouped or stacked, vertical or
// horizontal. Arrow shape: `category` (Utf8) + one numeric column per series. Options:
//   series: [{ column, label, color?, note? }]   (default: every numeric column)
//   mode: "stacked" (default grouped), horizontal, format (value format), yLabel (value-axis title)
//   signed: true          one series coloured by sign with --up / --down
//   highlight: "<cat>"    accent bar, others neutral; highlightLabel: text tag above it. With
//                         mode "stacked" the segments keep their series colours (e.g. a peer
//                         segment stacked on the universe) and the highlight adds the tag only.
//   marked: { categories: [...], label }   a second emphasis tier (grouped mode only)
//   guides: [{ value, label }]             dashed value reference lines (e.g. a benchmark)
//   range: [lo, hi]       maps the category bands evenly onto a numeric axis (histograms), so
//   xGuides: [{ value, label, tone? }] and xBands: [{ from, to, label }] can mark quantiles / means
//   labels: boolean       value labels on the bars (default: auto when the bars are sparse)
// Click/Enter selects the category; the legend shows the hovered category's values. Options are read
// only through `sanitizeOptions("Bar", …)`.
import { readToken } from "../../../../ui";
import { decodeArrow, renderOptions, strings } from "../../shared/arrow";
import type { OutputRenderer } from "../contracts";
import { mergedOptions } from "./options";
import { TABLE_RENDERER } from "./table";
import {
  type LegendItem,
  type PlotModel,
  type Rect,
  type ValueFormat,
  axisTitle,
  fitText,
  fmtOpt,
  fmtValue,
  focusRing,
  font,
  mountCanvasChart,
  niceTicks,
  obj,
  paintYAxis,
  seriesOpts,
  seriesToken,
  valueTag,
  yGutter,
} from "./canvas";

interface XGuide {
  readonly value: number;
  readonly label: string;
  readonly tone: "accent" | "muted";
}
interface BarData {
  readonly categories: readonly string[];
  readonly series: readonly { readonly label: string; readonly token: `--${string}`; readonly values: readonly number[]; readonly note: string | undefined }[];
  readonly stacked: boolean;
  readonly signed: boolean;
  readonly highlight: string | undefined;
  readonly highlightLabel: string;
  readonly marked: { readonly categories: ReadonlySet<string>; readonly label: string } | undefined;
  readonly selected: string | undefined;
  readonly horizontal: boolean;
  readonly format: ValueFormat | undefined;
  readonly yLabel: string;
  readonly guides: readonly { readonly value: number; readonly label: string }[];
  readonly range: readonly [number, number] | undefined;
  readonly xGuides: readonly XGuide[];
  readonly xBands: readonly { readonly from: number; readonly to: number; readonly label: string }[];
  readonly labels: boolean | undefined;
}

function parse(buf: ArrayBuffer, base: Readonly<Record<string, unknown>>): BarData {
  const t = decodeArrow(buf);
  const o: Readonly<Record<string, unknown>> = mergedOptions("Bar", base, renderOptions(t.metadata));
  const catCol = t.columns.find((c) => c.name === "category") ?? t.columns.find((c) => !c.numeric);
  const categories = catCol !== undefined ? strings(t, catCol.name) : [];
  let specs = seriesOpts(o["series"]).filter((s) => t.columns.some((c) => c.name === s.column && c.numeric));
  if (specs.length === 0) specs = t.columns.filter((c) => c.numeric && c !== catCol).map((c) => ({ column: c.name, label: c.name.replace(/_/g, " ") }));
  const series = specs.slice(0, 8).map((s, i) => ({
    label: s.label,
    token: seriesToken(i, s.color),
    values: (t.columns.find((c) => c.name === s.column)?.values ?? []).map((v) => (typeof v === "number" ? v : Number.NaN)),
    note: s.note,
  }));
  const list = (v: unknown): Record<string, unknown>[] => (Array.isArray(v) ? v.map(obj) : []);
  const num = (v: unknown): v is number => typeof v === "number" && Number.isFinite(v);
  const guides = list(o["guides"])
    .filter((g) => num(g["value"]))
    .map((g) => ({ value: g["value"] as number, label: typeof g["label"] === "string" ? g["label"] : "" }));
  const rg = o["range"];
  const range = Array.isArray(rg) && num(rg[0]) && num(rg[1]) && rg[1] > rg[0] ? ([rg[0], rg[1]] as const) : undefined;
  const marked = obj(o["marked"]);
  return {
    categories,
    series,
    stacked: o["mode"] === "stacked",
    signed: o["signed"] === true,
    highlight: typeof o["highlight"] === "string" ? o["highlight"] : undefined,
    highlightLabel: typeof o["highlightLabel"] === "string" ? o["highlightLabel"] : "",
    marked: Array.isArray(marked["categories"])
      ? { categories: new Set((marked["categories"] as unknown[]).map(String)), label: typeof marked["label"] === "string" ? marked["label"] : "Marked" }
      : undefined,
    selected: typeof o["selected"] === "string" ? o["selected"] : undefined,
    horizontal: o["horizontal"] === true,
    format: fmtOpt(o["format"]),
    yLabel: typeof o["yLabel"] === "string" ? o["yLabel"] : "",
    guides,
    range,
    xGuides: range === undefined ? [] : list(o["xGuides"]).filter((g) => num(g["value"])).map((g) => ({ value: g["value"] as number, label: typeof g["label"] === "string" ? g["label"] : "", tone: g["tone"] === "accent" ? "accent" : "muted" })),
    xBands:
      range === undefined
        ? []
        : list(o["xBands"])
            .filter((b) => num(b["from"]) && num(b["to"]))
            .map((b) => ({ from: b["from"] as number, to: b["to"] as number, label: typeof b["label"] === "string" ? b["label"] : "" })),
    labels: typeof o["labels"] === "boolean" ? o["labels"] : undefined,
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
  // Tiered colouring (by category) applies to grouped bars; stacked segments keep series colours.
  const tiered = !data.stacked && (data.highlight !== undefined || data.marked !== undefined);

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
    const cat = data.categories[ci] ?? "";
    if (tiered) {
      if (cat === data.highlight) return "--accent";
      if (data.marked?.categories.has(cat) === true) return "--text-muted";
      return "--text-ghost";
    }
    if (data.signed && k === 1) return v < 0 ? "--down" : "--up";
    return data.series[si]?.token ?? "--series-1";
  };

  const tip = (i: number): string => {
    const cat = data.categories[i] ?? "";
    const parts = data.series.map((s) => `${k > 1 ? `${s.label} ` : ""}${fmtValue(s.values[i] ?? Number.NaN, data.format)}${k === 1 && s.label !== "" ? ` ${s.label.toLowerCase()}` : ""}`);
    if (data.stacked && k > 1) parts.push(`total ${fmtValue(data.series.reduce((a, s) => a + (Number.isFinite(s.values[i] ?? Number.NaN) ? (s.values[i] as number) : 0), 0), data.format)}`);
    const extra = cat === data.highlight && data.highlightLabel !== "" ? ` · ${data.highlightLabel}` : data.marked?.categories.has(cat) === true ? ` · ${data.marked.label}` : "";
    return `${cat} · ${parts.join(" · ")}${extra}`;
  };

  const model: PlotModel = {
    count: () => n,
    empty: () => n === 0 || k === 0 || data.series.every((s) => s.values.every((v) => !Number.isFinite(v))),
    key: (i) => data.categories[i],
    tip,
    anchor: (i) => {
      const b = bands[i];
      if (b === undefined) return { x: 0, y: 0 };
      return data.horizontal ? { x: b.x + b.w * 0.6, y: b.y + b.h } : { x: b.x + b.w / 2, y: rect.y + 4 };
    },
    legend: (active) =>
      tiered
        ? []
        : data.series.map((s) => (active >= 0 ? `${fmtValue(s.values[active] ?? Number.NaN, data.format)}` : (s.note ?? ""))),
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
      const rawTicks = niceTicks(lo, hi, data.horizontal ? Math.max(2, Math.floor(size.w / 90)) : Math.max(2, Math.floor(size.h / 44)));
      // Whole-number formats (counts) keep whole-number ticks only.
      const ticks = data.format === "num0" || data.format === "int" ? rawTicks.filter((t) => Number.isInteger(t)) : rawTicks;
      const vMin = ticks[0] ?? lo;
      let vMax = ticks[ticks.length - 1] ?? hi;
      const span0 = vMax - vMin || 1;
      ctx.font = font("--fs-micro");
      const hasTop = data.yLabel !== "" || data.xGuides.length > 0 || data.highlightLabel !== "";
      if (!data.horizontal) {
        const left = yGutter(ctx, ticks, data.format);
        const top = hasTop ? 20 : 10;
        rect = { x: left, y: top, w: Math.max(10, size.w - left - 8), h: Math.max(10, size.h - top - 20) };
      } else {
        let labelW = 0;
        for (const c of data.categories) labelW = Math.max(labelW, ctx.measureText(c).width);
        const left = Math.min(Math.ceil(labelW) + 10, Math.floor(size.w * 0.35));
        rect = { x: left, y: 6, w: Math.max(10, size.w - left - 16), h: Math.max(10, size.h - 6 - 18) };
      }
      const r = rect;
      // Headroom for the highlight tag / value labels above the tallest bar.
      if (!data.horizontal && (data.highlightLabel !== "" || data.labels !== false) && hi > 0) vMax = Math.max(vMax, hi + (span0 * (data.highlightLabel !== "" ? 34 : 22)) / Math.max(40, r.h));
      const span = vMax - vMin || 1;
      const toV = data.horizontal ? (v: number): number => r.x + ((v - vMin) / span) * r.w : (v: number): number => r.y + r.h - ((v - vMin) / span) * r.h;
      // Value grid.
      if (!data.horizontal) {
        paintYAxis(ctx, r, ticks, toV, data.format);
        axisTitle(ctx, data.yLabel, 2, 3);
      } else {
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
      // Numeric x for histograms: category band i covers [lo + i·w, lo + (i+1)·w].
      const toX = data.range !== undefined && !data.horizontal ? (v: number): number => r.x + ((v - (data.range?.[0] ?? 0)) / ((data.range?.[1] ?? 1) - (data.range?.[0] ?? 0))) * r.w : undefined;
      if (toX !== undefined)
        for (const b of data.xBands) {
          const x0 = toX(b.from);
          const x1 = toX(b.to);
          ctx.fillStyle = readToken("--glass");
          ctx.fillRect(Math.round(x0), r.y, Math.max(1, Math.round(x1 - x0)), r.h);
          if (b.label !== "") {
            ctx.font = font("--fs-micro", 500);
            ctx.fillStyle = readToken("--text-faint");
            ctx.textAlign = "center";
            ctx.textBaseline = "bottom";
            ctx.fillText(b.label, (x0 + x1) / 2, r.y + r.h - 3);
          }
        }
      const gap = k > 1 && !data.stacked ? 2 : 0;
      // Thin marks: each bar at most 56px, the group centred in its band.
      const per = data.stacked ? 1 : k;
      const barLen = Math.max(1, Math.min(56, (bandLen * (n > 12 ? 0.82 : 0.7) - gap * (per - 1)) / per));
      const groupLen = barLen * per + gap * (per - 1);
      bands = [];
      const zero = toV(Math.max(vMin, Math.min(vMax, 0)));
      const labels: { text: string; x: number; y: number; neg: boolean; token: `--${string}` }[] = [];
      let highlightTop: { x: number; y: number } | undefined;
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
          const fill = fillFor(si, i, v);
          // Signed bars: the muted up/down fill with a full-tone cap at the value end.
          const signedFill = fill === "--up" || fill === "--down";
          ctx.fillStyle = readToken(signedFill ? (fill === "--up" ? "--up-fill-strong" : "--down-fill-strong") : fill);
          const lo2 = Math.min(p0, p1);
          let len = Math.abs(p1 - p0);
          if (len < 1 && v !== 0) len = 1;
          if (data.horizontal) ctx.fillRect(Math.round(lo2), Math.round(start), Math.round(len) || 1, Math.max(1, Math.round(barLen)));
          else ctx.fillRect(Math.round(start), Math.round(lo2), Math.max(1, Math.round(barLen)), Math.round(len) || 1);
          if (signedFill) {
            ctx.fillStyle = readToken(fill);
            const capAt = v >= 0 ? (data.horizontal ? lo2 + len - 2 : lo2) : data.horizontal ? lo2 : lo2 + len - 2;
            if (data.horizontal) ctx.fillRect(Math.round(capAt), Math.round(start), 2, Math.max(1, Math.round(barLen)));
            else ctx.fillRect(Math.round(start), Math.round(capAt), Math.max(1, Math.round(barLen)), 2);
          }
          // 1px surface spacer between stacked segments.
          if (data.stacked && si > 0) {
            ctx.fillStyle = readToken("--bg");
            if (data.horizontal) ctx.fillRect(Math.round(p0) - (v < 0 ? 1 : 0), Math.round(start), 1, Math.round(barLen));
            else ctx.fillRect(Math.round(start), Math.round(p0) - (v < 0 ? 0 : 1), Math.round(barLen), 1);
          }
          // Value labels (the highlighted bar carries its own tag instead).
          if (!data.stacked && v !== 0 && !(cat === data.highlight && data.highlightLabel !== "")) {
            const text = fmtValue(v, data.format);
            const tone: `--${string}` = fill === "--accent" ? "--accent" : fill === "--up" || fill === "--down" ? fill : "--text-muted";
            if (data.horizontal) labels.push({ text, x: v < 0 ? lo2 - 4 : lo2 + len + 4, y: start + barLen / 2, neg: v < 0, token: tone });
            else labels.push({ text, x: start + barLen / 2, y: v < 0 ? lo2 + len + 3 : lo2 - 3, neg: v < 0, token: tone });
          }
          if (cat === data.highlight && !data.horizontal) highlightTop = { x: start + barLen / 2, y: Math.min(highlightTop?.y ?? Number.POSITIVE_INFINITY, lo2) };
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
      // Value labels when they fit (sparse bars), in the bar's tone.
      ctx.font = font("--fs-micro", 500);
      const widest = labels.reduce((m, l) => Math.max(m, ctx.measureText(l.text).width), 0);
      const fits = data.horizontal ? barLen >= 9 : widest <= barLen + 6;
      const auto = labels.length > 0 && labels.length <= 40 && fits;
      if (data.labels ?? auto) {
        for (const l of labels) {
          ctx.fillStyle = readToken(l.token);
          if (data.horizontal) {
            ctx.textAlign = l.neg ? "right" : "left";
            ctx.textBaseline = "middle";
          } else {
            ctx.textAlign = "center";
            ctx.textBaseline = l.neg ? "top" : "bottom";
          }
          ctx.fillText(l.text, l.x, l.y);
        }
      }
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
          const text = `${g.label} ${fmtValue(g.value, data.format)}`;
          if (data.horizontal) valueTag(ctx, text, Math.min(p + 4, r.x + r.w), r.y + 7, { bg: "--surface-3", fg: "--text", border: "--line-strong", align: p + 8 > r.x + r.w * 0.7 ? "right" : "left" });
          else valueTag(ctx, text, r.x + r.w, p, { bg: "--surface-3", fg: "--text", border: "--line-strong", align: "right" });
        }
      }
      // Vertical guides on a histogram axis (quantiles, mean …), labels staggered along the top.
      if (toX !== undefined) {
        const placed: { x0: number; x1: number; row: number }[] = [];
        for (const g of data.xGuides) {
          const gx = Math.round(toX(g.value)) + 0.5;
          if (gx < r.x || gx > r.x + r.w) continue;
          ctx.save();
          ctx.setLineDash(g.tone === "accent" ? [] : [3, 3]);
          ctx.strokeStyle = readToken(g.tone === "accent" ? "--accent-line" : "--line-strong");
          ctx.beginPath();
          ctx.moveTo(gx, r.y - 4);
          ctx.lineTo(gx, r.y + r.h);
          ctx.stroke();
          ctx.restore();
          if (g.label === "") continue;
          ctx.font = font("--fs-micro", 500);
          const tw = ctx.measureText(g.label).width;
          const x0 = gx + 3 + tw <= r.x + r.w ? gx + 3 : gx - 3 - tw;
          let row = 0;
          while (placed.some((p) => p.row === row && !(x0 + tw + 4 < p.x0 || x0 > p.x1 + 4))) row += 1;
          placed.push({ x0, x1: x0 + tw, row });
          ctx.fillStyle = readToken(g.tone === "accent" ? "--accent" : "--text-muted");
          ctx.textAlign = "left";
          ctx.textBaseline = "top";
          ctx.fillText(g.label, x0, r.y - 16 + row * 11 + (row > 0 ? 6 : 0));
        }
      }
      // The highlighted bar's tag (e.g. the selected security and its score).
      if (highlightTop !== undefined && data.highlightLabel !== "") {
        // Above its neighbours' value labels.
        const tagY = Math.max(r.y + 7, highlightTop.y - 26);
        const align = highlightTop.x > r.x + r.w - 80 ? "right" : highlightTop.x < r.x + 80 ? "left" : "center";
        valueTag(ctx, data.highlightLabel, align === "right" ? highlightTop.x + 10 : align === "left" ? highlightTop.x - 10 : highlightTop.x, tagY, { bg: "--accent", fg: "--bg", align });
      }
      // Category labels.
      ctx.font = font("--fs-micro");
      if (data.horizontal) {
        ctx.textAlign = "right";
        ctx.textBaseline = "middle";
        const every = Math.max(1, Math.ceil(12 / bandLen));
        data.categories.forEach((c, i) => {
          if (i % every !== 0) return;
          ctx.fillStyle = readToken(c === data.selected || c === data.highlight ? "--text" : "--text-muted");
          ctx.fillText(fitText(ctx, c, r.x - 8), r.x - 6, r.y + (i + 0.5) * bandLen);
        });
      } else {
        ctx.textAlign = "center";
        ctx.textBaseline = "top";
        let widest2 = 0;
        for (const c of data.categories) widest2 = Math.max(widest2, ctx.measureText(c).width);
        const every = Math.max(1, Math.ceil((Math.min(widest2, 90) + 8) / bandLen));
        data.categories.forEach((c, i) => {
          if (i % every !== 0 && c !== data.highlight) return;
          ctx.fillStyle = readToken(c === data.highlight ? "--accent" : c === data.selected ? "--text" : "--text-muted");
          ctx.fillText(fitText(ctx, c, bandLen * every - 6), r.x + (i + 0.5) * bandLen, r.y + r.h + 5);
        });
      }
    },
  };
  let legend: LegendItem[];
  if (tiered) {
    legend = [{ label: data.series[0]?.label ?? "All", token: "--text-ghost", shape: "block" }];
    if (data.marked !== undefined) legend.push({ label: data.marked.label, token: "--text-muted", shape: "block" });
    if (data.highlight !== undefined) legend.push({ label: data.highlightLabel !== "" ? data.highlightLabel : data.highlight, token: "--accent", shape: "block" });
    if (legend.length < 2) legend = [];
  } else if (data.signed && k === 1) legend = [];
  else legend = data.series.map((s) => ({ label: s.label, token: s.token, shape: "block" as const }));
  return { model, legend };
}

export const BAR_RENDERER: OutputRenderer = {
  kind: "Bar",
  render(container, arrow, options, onSelect) {
    let current = arrow;
    const first = barModel(parse(arrow, options));
    const chart = mountCanvasChart(
      container,
      { kind: "bar", label: "Bar chart", onSelect: onSelect === undefined ? undefined : (key) => onSelect({ key }), data: () => current, table: TABLE_RENDERER },
      first.model,
      first.legend,
    );
    return {
      update(buf) {
        current = buf;
        const next = barModel(parse(buf, options));
        chart.setModel(next.model, next.legend);
      },
      setVisible: (v) => chart.setVisible(v),
      dispose: () => chart.dispose(),
    };
  },
};
