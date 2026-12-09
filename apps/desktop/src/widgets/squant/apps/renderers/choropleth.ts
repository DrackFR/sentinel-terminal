// `Choropleth` renderer (SPEC-0016 §4.5): Canvas 2D equirectangular world map from the bundled
// simplified outline (`../world/outline.ts`, decoded once and cached). Arrow shape: `iso3` (Utf8),
// `value` (F64), optional `label` (Utf8, e.g. the country name). Options: `scale: "sequential" |
// "diverging"` (the --heat ramp; diverging is centred on `mid`, default 0), `unit`, `format`,
// `selected` (ISO3 drawn with an accent outline). Click / Enter selects the ISO3.
import { readToken } from "../../../../ui";
import { decodeArrow, numbers, renderOptions, strings } from "../../shared/arrow";
import type { OutputRenderer } from "../contracts";
import { type CountryShape, OUTLINE_BOUNDS, worldOutline } from "../world/outline";
import { type PlotModel, type Rgba, type ValueFormat, cssColor, fmtValue, font, mix, mountCanvasChart, parseColor } from "./canvas";

interface ChoroData {
  readonly iso3: readonly string[];
  readonly values: readonly number[];
  readonly labels: readonly string[];
  readonly diverging: boolean;
  readonly mid: number;
  readonly unit: string;
  readonly format: ValueFormat | undefined;
  readonly selected: string | undefined;
}

function parse(buf: ArrayBuffer, base: Readonly<Record<string, unknown>>): ChoroData {
  const t = decodeArrow(buf);
  const o = { ...base, ...renderOptions(t.metadata) };
  if (base["selected"] !== undefined) o["selected"] = base["selected"];
  const iso3 = strings(t, "iso3").map((s) => s.toUpperCase());
  const hasLabel = t.columns.some((c) => c.name === "label");
  const fmt = o["format"];
  return {
    iso3,
    values: numbers(t, "value"),
    labels: hasLabel ? strings(t, "label") : iso3,
    diverging: o["scale"] === "diverging",
    mid: typeof o["mid"] === "number" ? o["mid"] : 0,
    unit: typeof o["unit"] === "string" ? o["unit"] : "",
    format: fmt === "pct" || fmt === "num0" || fmt === "num1" || fmt === "num2" ? fmt : undefined,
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
    tip: (i) => `${data.labels[i] || data.iso3[i] || ""} · ${valueText(data.values[i] ?? Number.NaN)}`,
    anchor: (i) => centroid.get(data.iso3[i] ?? "") ?? { x: 0, y: 0 },
    hit: (x, y) => {
      const iso = countryAt((x - ox) / scale + minLon, maxLat - (y - oy) / scale);
      return iso === undefined ? -1 : (index.get(iso) ?? -1);
    },
    paint(ctx, size, st) {
      const shapes = placed();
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
          for (let k = 0; best !== undefined && k + 1 < best.length; k += 2) {
            x0 = Math.min(x0, best[k] ?? 0);
            x1 = Math.max(x1, best[k] ?? 0);
            y0 = Math.min(y0, best[k + 1] ?? 0);
          }
          centroid.set(p.shape.iso3, { x: px((x0 + x1) / 2), y: py(y0) });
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
      // Ramp legend, bottom-left over the ocean.
      if (finite.length > 0) {
        const lw = Math.min(140, Math.max(60, size.w * 0.16));
        const lx = Math.max(8, ox + 8);
        const ly = size.h - 22;
        const steps = Math.max(1, Math.round(lw / 2));
        for (let k = 0; k < steps; k += 1) {
          const v = data.diverging ? data.mid - spread + (2 * spread * k) / (steps - 1 || 1) : vMin + ((vMax - vMin) * k) / (steps - 1 || 1);
          ctx.fillStyle = cssColor(colorOf(v));
          ctx.fillRect(lx + (k * lw) / steps, ly, lw / steps + 0.5, 6);
        }
        ctx.font = font("--fs-micro");
        ctx.fillStyle = readToken("--text-faint");
        ctx.textBaseline = "top";
        const lo = data.diverging ? data.mid - spread : vMin;
        const hi = data.diverging ? data.mid + spread : vMax;
        ctx.textAlign = "left";
        ctx.fillText(`${data.diverging && devs.length >= 10 ? "≤ " : ""}${valueText(lo)}`, lx, ly + 9);
        ctx.textAlign = "right";
        ctx.fillText(`${capped || (data.diverging && devs.length >= 10) ? "≥ " : ""}${valueText(hi)}`, lx + lw, ly + 9);
        if (data.diverging) {
          ctx.textAlign = "center";
          ctx.fillText(valueText(data.mid), lx + lw / 2, ly + 9);
        }
      }
    },
  };
}

export const CHOROPLETH_RENDERER: OutputRenderer = {
  kind: "Choropleth",
  render(container, arrow, options, onSelect) {
    const chart = mountCanvasChart(
      container,
      { kind: "choropleth", label: "World map", onSelect: onSelect === undefined ? undefined : (key) => onSelect({ key }) },
      choroModel(parse(arrow, options)),
      [],
    );
    return {
      update: (buf) => chart.setModel(choroModel(parse(buf, options)), []),
      setVisible: (v) => chart.setVisible(v),
      dispose: () => chart.dispose(),
    };
  },
};
