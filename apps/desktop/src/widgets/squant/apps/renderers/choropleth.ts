// `Choropleth` renderer (SPEC-0016 §4.5): Canvas 2D equirectangular world map from the bundled
// simplified outline (`../world/outline.ts`, decoded once and cached). Arrow shape: `iso3` (Utf8),
// `value` (F64), optional `label` (Utf8, e.g. the country name) and `known_at` (date, shown in the
// tooltip). Options: `scale: "sequential" | "diverging"` (the --heat ramp; diverging is centred on
// `mid`, default 0), `unit`, `format`, `legendTitle` (title over the scale bar), `selected` (ISO3
// drawn with an accent outline and a value tag). Click / Enter selects the ISO3. Options are read
// only through `sanitizeOptions("Choropleth", …)`.
import { readToken } from "../../../../ui";
import { decodeArrow, numbers, renderOptions, strings } from "../../shared/arrow";
import type { OutputRenderer } from "../contracts";
import { mergedOptions } from "./options";
import { TABLE_RENDERER } from "./table";
import { type CountryShape, OUTLINE_BOUNDS, worldOutline } from "../../shared/world/outline";
import { type PlotModel, type Rgba, type ValueFormat, axisTitle, cssColor, fmtOpt, fmtValue, font, mix, mountCanvasChart, parseColor, valueTag } from "./canvas";

interface ChoroData {
  readonly iso3: readonly string[];
  readonly values: readonly number[];
  readonly labels: readonly string[];
  readonly knownAt: readonly string[];
  readonly legendTitle: string;
  readonly diverging: boolean;
  readonly mid: number;
  readonly unit: string;
  readonly format: ValueFormat | undefined;
  readonly selected: string | undefined;
}

function parse(buf: ArrayBuffer, base: Readonly<Record<string, unknown>>): ChoroData {
  const t = decodeArrow(buf);
  const o: Readonly<Record<string, unknown>> = mergedOptions("Choropleth", base, renderOptions(t.metadata));
  const iso3 = strings(t, "iso3").map((s) => s.toUpperCase());
  const hasLabel = t.columns.some((c) => c.name === "label");
  const known = t.columns.find((c) => c.name === "known_at");
  return {
    iso3,
    values: numbers(t, "value"),
    labels: hasLabel ? strings(t, "label") : iso3,
    knownAt: (known?.values ?? []).map((v) => (typeof v === "number" ? new Date(v).toISOString().slice(0, 10) : typeof v === "string" ? v : "")),
    legendTitle: typeof o["legendTitle"] === "string" ? o["legendTitle"] : "",
    diverging: o["scale"] === "diverging",
    mid: typeof o["mid"] === "number" ? o["mid"] : 0,
    unit: typeof o["unit"] === "string" ? o["unit"] : "",
    format: fmtOpt(o["format"]),
    selected: typeof o["selected"] === "string" ? o["selected"].toUpperCase() : undefined,
  };
}

interface Placed {
  readonly shape: CountryShape;
  readonly bbox: readonly [number, number, number, number];
}

let placedCache: readonly Placed[] | undefined;
function placed(): readonly Placed[] {
  placedCache ??= worldOutline().map((shape) => {
    let x0 = 180;
    let y0 = 90;
    let x1 = -180;
    let y1 = -90;
    for (const r of shape.rings)
      for (let i = 0; i + 1 < r.length; i += 2) {
        const x = r[i] ?? 0;
        const y = r[i + 1] ?? 0;
        if (x < x0) x0 = x;
        if (x > x1) x1 = x;
        if (y < y0) y0 = y;
        if (y > y1) y1 = y;
      }
    return { shape, bbox: [x0, y0, x1, y1] as const };
  });
  return placedCache;
}

function inRing(r: Float32Array, lon: number, lat: number): boolean {
  let inside = false;
  const n = r.length / 2;
  for (let i = 0, j = n - 1; i < n; j = i, i += 1) {
    const xi = r[i * 2] ?? 0;
    const yi = r[i * 2 + 1] ?? 0;
    const xj = r[j * 2] ?? 0;
    const yj = r[j * 2 + 1] ?? 0;
    if (yi > lat !== yj > lat && lon < ((xj - xi) * (lat - yi)) / (yj - yi || 1e-12) + xi) inside = !inside;
  }
  return inside;
}

/** ISO3 of the country containing (lon, lat), or undefined. */
export function countryAt(lon: number, lat: number): string | undefined {
  for (const p of placed()) {
    const [x0, y0, x1, y1] = p.bbox;
    if (lon < x0 || lon > x1 || lat < y0 || lat > y1) continue;
    let inside = false;
    for (const r of p.shape.rings) if (inRing(r, lon, lat)) inside = !inside;
    if (inside) return p.shape.iso3;
  }
  return undefined;
}

const POS: readonly `--${string}`[] = ["--heat-0", "--heat-p1", "--heat-p2", "--heat-p3"];
const NEG: readonly `--${string}`[] = ["--heat-0", "--heat-n1", "--heat-n2", "--heat-n3"];

function ramp(stops: readonly `--${string}`[], t: number): Rgba {
  const cols = stops.map((s) => parseColor(readToken(s)));
  const k = Math.max(0, Math.min(1, t)) * (cols.length - 1);
  const i = Math.min(cols.length - 2, Math.floor(k));
  return mix(cols[i] as Rgba, cols[i + 1] as Rgba, k - i);
}

function choroModel(data: ChoroData): PlotModel {
  const n = data.iso3.length;
  const index = new Map<string, number>();
  data.iso3.forEach((c, i) => index.set(c, i));
  const finite = data.values.filter((v) => Number.isFinite(v)).sort((a, b) => a - b);
  // Robust domain: the 90th percentile caps the ramp so a few extreme values do not flatten the
  // rest (values beyond it take the end colour; the legend marks the cap with "≥").
  const q = (p: number): number => finite[Math.min(finite.length - 1, Math.max(0, Math.round((finite.length - 1) * p)))] ?? 0;
  const vMin = finite.length > 0 ? q(0) : 0;
  const rawMax = finite.length > 0 ? q(1) : 1;
  const vMax = finite.length >= 10 ? q(0.9) : rawMax;
  const capped = vMax < rawMax;
  const devs = finite.map((v) => Math.abs(v - data.mid)).sort((a, b) => a - b);
  const spread = (devs.length >= 10 ? devs[Math.round((devs.length - 1) * 0.9)] : devs[devs.length - 1]) || 1;
  const colorOf = (v: number): Rgba => {
    if (data.diverging) {
      const t = Math.max(-1, Math.min(1, (v - data.mid) / spread));
      return t >= 0 ? ramp(POS, 0.15 + 0.85 * t) : ramp(NEG, 0.15 + 0.85 * -t);
    }
    return ramp(POS, 1 / 3 + (2 / 3) * Math.max(0, Math.min(1, (v - vMin) / (vMax - vMin || 1))));
  };
  let scale = 1;
  let ox = 0;
  let oy = 0;
  const { minLon, maxLon, minLat, maxLat } = OUTLINE_BOUNDS;
  const px = (lon: number): number => ox + (lon - minLon) * scale;
  const py = (lat: number): number => oy + (maxLat - lat) * scale;
  const centroid = new Map<string, { x: number; y: number }>();
  const boxes = new Map<string, { x0: number; y0: number; x1: number; y1: number }>();
  const valueText = (v: number): string => `${fmtValue(v, data.format ?? "num1")}${data.unit}`;

  const tracePath = (ctx: CanvasRenderingContext2D, shape: CountryShape): void => {
    ctx.beginPath();
    for (const r of shape.rings) {
      for (let i = 0; i + 1 < r.length; i += 2) {
        const x = px(r[i] ?? 0);
        const y = py(r[i + 1] ?? 0);
        if (i === 0) ctx.moveTo(x, y);
        else ctx.lineTo(x, y);
      }
      ctx.closePath();
    }
  };

  return {
    count: () => n,
    key: (i) => data.iso3[i],
    tip: (i) => {
      const known = data.knownAt[i];
      return `${data.labels[i] || data.iso3[i] || ""} · ${valueText(data.values[i] ?? Number.NaN)}${known !== undefined && known !== "" ? ` · known ${known}` : ""}`;
    },
    anchor: (i) => centroid.get(data.iso3[i] ?? "") ?? { x: 0, y: 0 },
    hit: (x, y) => {
      const iso = countryAt((x - ox) / scale + minLon, maxLat - (y - oy) / scale);
      return iso === undefined ? -1 : (index.get(iso) ?? -1);
    },
    paint(ctx, size, st) {
      const shapes = placed();
      // Anchors follow the current layout (recomputed every paint).
      centroid.clear();
      boxes.clear();
      scale = Math.min(size.w / (maxLon - minLon), (size.h - 4) / (maxLat - minLat));
      ox = (size.w - (maxLon - minLon) * scale) / 2;
      oy = (size.h - (maxLat - minLat) * scale) / 2;
      const noData = readToken("--surface-2");
      const border = readToken("--bg");
      const active = st.hover >= 0 ? st.hover : st.focused ? st.focus : -1;
      const activeIso = active >= 0 ? data.iso3[active] : undefined;
      let selectedShape: CountryShape | undefined;
      let activeShape: CountryShape | undefined;
      ctx.save();
      ctx.beginPath();
      ctx.rect(ox, oy, (maxLon - minLon) * scale, (maxLat - minLat) * scale);
      ctx.clip();
      ctx.lineJoin = "round";
      for (const p of shapes) {
        const i = index.get(p.shape.iso3);
        const v = i !== undefined ? (data.values[i] ?? Number.NaN) : Number.NaN;
        tracePath(ctx, p.shape);
        ctx.fillStyle = Number.isFinite(v) ? cssColor(colorOf(v)) : noData;
        ctx.fill("evenodd");
        ctx.lineWidth = 0.6;
        ctx.strokeStyle = border;
        ctx.stroke();
        if (i !== undefined && !centroid.has(p.shape.iso3)) {
          // Anchor at the bottom-centre of the largest ring's box (tooltip opens below it).
          let best: Float32Array | undefined;
          for (const r of p.shape.rings) if (best === undefined || r.length > best.length) best = r;
          let x0 = 180;
          let x1 = -180;
          let y0 = 90;
          let y1 = -90;
          for (let k = 0; best !== undefined && k + 1 < best.length; k += 2) {
            x0 = Math.min(x0, best[k] ?? 0);
            x1 = Math.max(x1, best[k] ?? 0);
            y0 = Math.min(y0, best[k + 1] ?? 0);
            y1 = Math.max(y1, best[k + 1] ?? 0);
          }
          centroid.set(p.shape.iso3, { x: px((x0 + x1) / 2), y: py(y0) });
          boxes.set(p.shape.iso3, { x0: px(x0), x1: px(x1), y0: py(y1), y1: py(y0) });
        }
        if (p.shape.iso3 === data.selected) selectedShape = p.shape;
        if (p.shape.iso3 === activeIso) activeShape = p.shape;
      }
      if (activeShape !== undefined && activeShape !== selectedShape) {
        tracePath(ctx, activeShape);
        ctx.lineWidth = st.hover >= 0 ? 1 : 1.5;
        ctx.strokeStyle = readToken(st.hover >= 0 ? "--text-muted" : "--accent-line");
        ctx.stroke();
      }
      if (selectedShape !== undefined) {
        tracePath(ctx, selectedShape);
        ctx.lineWidth = 1.5;
        ctx.strokeStyle = readToken("--accent");
        ctx.stroke();
      }
      ctx.restore();
      // The selected country's value tag, to the right of its shape.
      const selIdx = data.selected !== undefined ? index.get(data.selected) : undefined;
      const selBox = data.selected !== undefined ? boxes.get(data.selected) : undefined;
      if (selIdx !== undefined && selBox !== undefined) {
        const text = `${data.labels[selIdx] || data.iso3[selIdx] || ""} ${valueText(data.values[selIdx] ?? Number.NaN)}`;
        const right = selBox.x1 + 8 + text.length * 6 < size.w;
        valueTag(ctx, text, right ? selBox.x1 + 6 : selBox.x0 - 6, (selBox.y0 + selBox.y1) / 2, { bg: "--accent", fg: "--bg", align: right ? "left" : "right" });
      }
      // Scale bar, bottom-left over the ocean: title, ramp, end and mid ticks, a no-data swatch.
      if (finite.length > 0) {
        const lw = Math.round(Math.min(220, Math.max(110, size.w * 0.2)));
        const lx = Math.round(Math.max(10, ox + 10));
        const ly = Math.round(size.h - 30);
        axisTitle(ctx, data.legendTitle !== "" ? data.legendTitle : data.unit !== "" ? data.unit : "Value", lx, ly - 14);
        const steps = Math.max(1, Math.round(lw / 2));
        for (let k = 0; k < steps; k += 1) {
          const v = data.diverging ? data.mid - spread + (2 * spread * k) / (steps - 1 || 1) : vMin + ((vMax - vMin) * k) / (steps - 1 || 1);
          ctx.fillStyle = cssColor(colorOf(v));
          ctx.fillRect(lx + (k * lw) / steps, ly, lw / steps + 0.5, 8);
        }
        ctx.strokeStyle = readToken("--line");
        ctx.lineWidth = 1;
        ctx.strokeRect(lx - 0.5, ly - 0.5, lw + 1, 9);
        ctx.font = font("--fs-micro");
        ctx.fillStyle = readToken("--text-muted");
        ctx.textBaseline = "top";
        const lo = data.diverging ? data.mid - spread : vMin;
        const hi = data.diverging ? data.mid + spread : vMax;
        const tick = (x: number): void => {
          ctx.fillStyle = readToken("--line-strong");
          ctx.fillRect(Math.round(x), ly + 8, 1, 3);
          ctx.fillStyle = readToken("--text-muted");
        };
        tick(lx);
        tick(lx + lw - 1);
        ctx.textAlign = "left";
        ctx.fillText(`${data.diverging && devs.length >= 10 ? "≤ " : ""}${valueText(lo)}`, lx, ly + 12);
        ctx.textAlign = "right";
        ctx.fillText(`${capped || (data.diverging && devs.length >= 10) ? "≥ " : ""}${valueText(hi)}`, lx + lw, ly + 12);
        const midV = data.diverging ? data.mid : (vMin + vMax) / 2;
        tick(lx + lw / 2);
        ctx.textAlign = "center";
        ctx.fillText(valueText(midV), lx + lw / 2, ly + 12);
        // No-data swatch.
        const nx = lx + lw + 16;
        ctx.fillStyle = noData;
        ctx.fillRect(nx, ly, 10, 8);
        ctx.strokeStyle = readToken("--line");
        ctx.strokeRect(nx - 0.5, ly - 0.5, 11, 9);
        ctx.fillStyle = readToken("--text-faint");
        ctx.textAlign = "left";
        ctx.textBaseline = "middle";
        ctx.fillText("No data", nx + 15, ly + 4.5);
      }
    },
  };
}

export const CHOROPLETH_RENDERER: OutputRenderer = {
  kind: "Choropleth",
  render(container, arrow, options, onSelect) {
    let current = arrow;
    const chart = mountCanvasChart(
      container,
      { kind: "choropleth", label: "World map", onSelect: onSelect === undefined ? undefined : (key) => onSelect({ key }), data: () => current, table: TABLE_RENDERER },
      choroModel(parse(arrow, options)),
      [],
    );
    return {
      update: (buf) => {
        current = buf;
        chart.setModel(choroModel(parse(buf, options)), []);
      },
      setVisible: (v) => chart.setVisible(v),
      dispose: () => chart.dispose(),
    };
  },
};
