// Valuation pack (batch O): pictures of the host's tables. FFLD draws each method's value range as a bar with the
// price as a line; DCFMC draws the histogram of the simulated values. Rule S4: the host computed every number,
// these only place them on an axis.
import { fmtNumber } from "../../ui/format";
import { rowObjects, type CompanyAnswer, type CompanyTable } from "./api";

const SVG = "http://www.w3.org/2000/svg";

function el<K extends keyof SVGElementTagNameMap>(tag: K, attrs: Record<string, string | number>, text?: string): SVGElementTagNameMap[K] {
  const e = document.createElementNS(SVG, tag);
  for (const [k, v] of Object.entries(attrs)) e.setAttribute(k, String(v));
  if (text !== undefined) e.textContent = text;
  return e;
}

/** The `Price` fact as a number (the host writes it as plain `1234.56`), or null. */
export function priceOf(a: CompanyAnswer): number | null {
  const f = a.facts.find((x) => x.label === "Price");
  if (f === undefined) return null;
  const v = Number(f.value.replace(/[^0-9.-]/g, ""));
  return Number.isFinite(v) && v > 0 ? v : null;
}

function num(v: unknown): number | null {
  return typeof v === "number" && Number.isFinite(v) ? v : null;
}

/** FFLD: one horizontal bar per method from low to high, a tick at mid, the price as a vertical line. */
export function footballField(bars: CompanyTable, price: number | null): SVGSVGElement | null {
  const rows = rowObjects(bars)
    .map((r) => ({ method: String(r["method"] ?? ""), low: num(r["low"]), mid: num(r["mid"]), high: num(r["high"]) }))
    .filter((r): r is { method: string; low: number; mid: number | null; high: number } => r.low !== null && r.high !== null);
  if (rows.length === 0) return null;
  const xs = rows.flatMap((r) => [r.low, r.high]);
  if (price !== null) xs.push(price);
  let lo = Math.min(...xs);
  let hi = Math.max(...xs);
  if (hi - lo < 1e-9) {
    lo -= 1;
    hi += 1;
  }
  const pad = (hi - lo) * 0.05;
  lo -= pad;
  hi += pad;
  const labelW = 190;
  const plotW = 420;
  const rowH = 22;
  const top = 6;
  const height = top + rows.length * rowH + 22;
  const width = labelW + plotW + 10;
  const x = (v: number): number => labelW + ((v - lo) / (hi - lo)) * plotW;
  const svg = el("svg", { class: "co-chart co-ffld", viewBox: `0 0 ${width} ${height}`, width, height, role: "img" });
  svg.append(el("title", {}, "Value per share by method"));
  rows.forEach((r, i) => {
    const y = top + i * rowH;
    svg.append(el("text", { x: 4, y: y + 15, class: "co-chart__label" }, r.method.length > 30 ? `${r.method.slice(0, 29)}…` : r.method));
    const bar = el("rect", { x: x(r.low), y: y + 4, width: Math.max(2, x(r.high) - x(r.low)), height: rowH - 8, class: "co-chart__bar" });
    bar.append(el("title", {}, `${r.method}: ${fmtNumber(r.low, { dp: 2 })} – ${fmtNumber(r.high, { dp: 2 })}`));
    svg.append(bar);
    if (r.mid !== null) svg.append(el("line", { x1: x(r.mid), x2: x(r.mid), y1: y + 2, y2: y + rowH - 2, class: "co-chart__mid" }));
  });
  const axisY = top + rows.length * rowH + 14;
  for (const v of [lo + pad, (lo + hi) / 2, hi - pad]) svg.append(el("text", { x: x(v), y: axisY, class: "co-chart__axis", "text-anchor": "middle" }, fmtNumber(v, { dp: 2 })));
  if (price !== null) {
    const line = el("line", { x1: x(price), x2: x(price), y1: top, y2: top + rows.length * rowH, class: "co-chart__price" });
    line.append(el("title", {}, `Price ${fmtNumber(price, { dp: 2 })}`));
    svg.append(line);
  }
  return svg;
}

/** DCFMC: the host's histogram bins as columns, the price as a vertical line. */
export function histogram(bins: CompanyTable, price: number | null): SVGSVGElement | null {
  const rows = rowObjects(bins)
    .map((r) => ({ low: num(r["low"]), high: num(r["high"]), count: num(r["count"]) ?? 0 }))
    .filter((r): r is { low: number; high: number; count: number } => r.low !== null && r.high !== null);
  if (rows.length === 0) return null;
  const lo = rows[0]?.low ?? 0;
  const hi = rows[rows.length - 1]?.high ?? 1;
  const span = hi - lo > 1e-9 ? hi - lo : 1;
  const maxC = Math.max(1, ...rows.map((r) => r.count));
  const width = 520;
  const plotH = 140;
  const height = plotH + 24;
  const x = (v: number): number => 6 + ((v - lo) / span) * (width - 12);
  const svg = el("svg", { class: "co-chart co-hist", viewBox: `0 0 ${width} ${height}`, width, height, role: "img" });
  svg.append(el("title", {}, "Distribution of simulated value per share"));
  for (const r of rows) {
    const hgt = (r.count / maxC) * plotH;
    const rect = el("rect", { x: x(r.low), y: plotH - hgt, width: Math.max(1, x(r.high) - x(r.low) - 1), height: hgt, class: "co-chart__bar" });
    rect.append(el("title", {}, `${fmtNumber(r.low, { dp: 2 })} – ${fmtNumber(r.high, { dp: 2 })}: ${r.count}`));
    svg.append(rect);
  }
  svg.append(el("text", { x: 6, y: height - 6, class: "co-chart__axis" }, fmtNumber(lo, { dp: 2 })));
  svg.append(el("text", { x: width - 6, y: height - 6, class: "co-chart__axis", "text-anchor": "end" }, fmtNumber(hi, { dp: 2 })));
  if (price !== null && price >= lo && price <= hi) {
    const line = el("line", { x1: x(price), x2: x(price), y1: 0, y2: plotH, class: "co-chart__price" });
    line.append(el("title", {}, `Price ${fmtNumber(price, { dp: 2 })}`));
    svg.append(line);
  }
  return svg;
}

/** The picture of an answer, when its kind has one. */
export function companyChart(a: CompanyAnswer): HTMLElement | null {
  const table = (name: string): CompanyTable | undefined => a.tables.find((t) => t.name === name);
  let svg: SVGSVGElement | null = null;
  if (a.kind === "ffld") {
    const t = table("bars");
    svg = t === undefined ? null : footballField(t, priceOf(a));
  } else if (a.kind === "dcfmc") {
    const t = table("histogram");
    svg = t === undefined ? null : histogram(t, priceOf(a));
  }
  if (svg === null) return null;
  const wrap = document.createElement("div");
  wrap.className = "co-chart-wrap";
  wrap.append(svg);
  return wrap;
}
