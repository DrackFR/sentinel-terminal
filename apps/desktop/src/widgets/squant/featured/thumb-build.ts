// Builds the Featured thumbnail fixture (`thumb-fixture.json`) from the seeded demo generators.
// NOT imported by the gallery: only `__tests__/featured-thumbs.test.ts` runs it, to prove that the
// committed fixture equals what the generators produce today. Regenerate after a generator change
// (from apps/desktop):
//   SENTINEL_THUMB_FIXTURE=write npx vitest run src/widgets/squant/__tests__/featured-thumbs.test.ts
//
// Each sample runs exactly as the dot-app host's first run does: default params (`initialValues`),
// `as_of` = the app's AsOf param default, else "now" → the demo as_of (the demo client's rule), seed
// `DEMO_BASE_SEED + appIndex`. The reduction keeps what the app's MAIN view shows (§4.13 layouts):
// table cells formatted and heat-stepped like the Table renderer, series downsampled to at most
// SERIES_POINTS points, numbers rounded to 4 significant digits.
import { fmtNumber, heatStep } from "../../../ui";
import { findDemoApp } from "../demo/apps";
import { DEMO_BASE_SEED } from "../demo/apps/types";
import { DEMO_AS_OF } from "../demo/universe";
import { type Cell, type DecodedColumn, type DecodedTable, decodeArrow, renderOptions } from "../shared/arrow";
import { initialValues } from "../shared/params";
import { effectiveParamsMeta, rowKeyMeta } from "../shared/wire";
import type { BondrvThumb, EarnmonThumb, EcodashThumb, EqrvThumb, FscoreThumb, MiniCol, MiniRow, MiniSeries, MiniTable, Num, OscbtThumb, TechaThumb, ThumbCode, ThumbFixture } from "./thumb-types";
import { THUMB_CODES } from "./thumb-types";

/** Rows of a miniature table (what fits the 270 px thumbnail at 15 px per row). */
export const THUMB_TABLE_ROWS = 14;
/** Points per miniature series / bars per miniature candle chart. */
export const SERIES_POINTS = 120;

type Obj = Record<string, unknown>;
const obj = (v: unknown): Obj => (v !== null && typeof v === "object" && !Array.isArray(v) ? (v as Obj) : {});
const str = (v: unknown, d = ""): string => (typeof v === "string" ? v : d);

/** 4 significant digits; non-finite → null. */
export function r4(v: number): Num {
  if (!Number.isFinite(v)) return null;
  const r = Number(v.toPrecision(4));
  return Object.is(r, -0) ? 0 : r;
}

const col = (t: DecodedTable, name: string): DecodedColumn | undefined => t.columns.find((c) => c.name === name);
const nums = (t: DecodedTable, name: string): number[] => (col(t, name)?.values ?? []).map((v) => (typeof v === "number" ? v : Number.NaN));
const strs = (t: DecodedTable, name: string): string[] => (col(t, name)?.values ?? []).map((v) => (v === null ? "" : String(v)));

/** Evenly spaced indices (at most `n`, first and last kept). */
export function sampleIdx(len: number, n: number): number[] {
  if (len <= n) return Array.from({ length: len }, (_, i) => i);
  const out: number[] = [];
  for (let k = 0; k < n; k += 1) out.push(Math.round((k * (len - 1)) / (n - 1)));
  return out;
}
const sampled = (xs: readonly number[], idx: readonly number[]): Num[] => idx.map((i) => r4(xs[i] ?? Number.NaN));

// ---- Table cells, exactly as the Table renderer formats them ----

const isInt = (c: DecodedColumn): boolean => c.values.every((v) => v === null || (typeof v === "number" && Number.isInteger(v)));
const plus = (v: number, text: string): string => (v > 0 && !text.startsWith("0.0") ? `+${text}` : text);

function formatCell(v: Cell, c: DecodedColumn, fmt: string | undefined): string {
  if (v === null) return "—";
  if (c.temporal && typeof v === "number") return new Date(v).toISOString().slice(0, 10);
  if (typeof v !== "number") return String(v);
  switch (fmt) {
    case "num0":
      return fmtNumber(v, { dp: 0 });
    case "num1":
      return fmtNumber(v, { dp: 1 });
    case "num3":
      return fmtNumber(v, { dp: 3 });
    case "pct":
      return `${fmtNumber(v * 100, { dp: 2 })}%`;
    case "pct1":
      return `${fmtNumber(v * 100, { dp: 1 })}%`;
    case "spct":
      return `${plus(v, fmtNumber(v * 100, { dp: 2 }))}%`;
    case "spct1":
      return `${plus(v, fmtNumber(v * 100, { dp: 1 }))}%`;
    case "signed":
      return `${v > 0 ? "+" : v < 0 ? "−" : ""}${fmtNumber(Math.abs(v), { dp: 2 })}`;
    case "signed1":
      return `${v > 0 ? "+" : v < 0 ? "−" : ""}${fmtNumber(Math.abs(v), { dp: 1 })}`;
    case "num2":
    case "num":
      return fmtNumber(v, { dp: 2 });
    default:
      return isInt(c) ? fmtNumber(v, { dp: 0 }) : fmtNumber(v, { dp: 2 });
  }
}

interface ColPick {
  readonly name: string;
  readonly w: number;
  /** Header override (when the app's header is too long for the miniature). */
  readonly label?: string;
}

/**
 * The first THUMB_TABLE_ROWS rows of a Table output with the picked columns: header labels, cell
 * text, heat steps (render `heat`: diverging → kit `heatStep(v − mid, range)`) and signed tones as
 * the Table renderer shows them; `selectedKey` marks the selected row.
 */
function miniTable(t: DecodedTable, picks: readonly ColPick[], selectedKey: string | undefined): MiniTable {
  const ro = renderOptions(t.metadata);
  const colOpts = obj(ro["columns"]);
  const heatRaw = obj(ro["heat"]);
  const heatCols = Array.isArray(heatRaw["columns"]) ? (heatRaw["columns"] as unknown[]).map(String) : [];
  const sequential = heatRaw["scale"] === "sequential";
  const mid = typeof heatRaw["mid"] === "number" ? heatRaw["mid"] : 0;
  let scale = typeof heatRaw["range"] === "number" && heatRaw["range"] > 0 ? heatRaw["range"] : 0;
  if (scale === 0) {
    for (const c of t.columns) if (heatCols.includes(c.name)) for (const v of c.values) if (typeof v === "number") scale = Math.max(scale, sequential ? v : Math.abs(v - mid));
    if (scale <= 0) scale = 1;
  }
  const keyName = rowKeyMeta(t.metadata) ?? t.columns[0]?.name ?? "";
  const keys = strs(t, keyName);
  const cols: MiniCol[] = picks.map((p) => {
    const c = col(t, p.name);
    const o = obj(colOpts[p.name]);
    const heat = heatCols.includes(p.name);
    const right = c !== undefined && (c.numeric || c.temporal);
    return { label: p.label ?? str(o["label"], p.name.replace(/_/g, " ")), align: heat ? "c" : right ? "r" : "l", w: p.w, heat };
  });
  const n = Math.min(t.rows, THUMB_TABLE_ROWS);
  const rows: MiniRow[] = [];
  for (let i = 0; i < n; i += 1) {
    const cells: string[] = [];
    const heat: Num[] = [];
    const tone: number[] = [];
    for (const p of picks) {
      const c = col(t, p.name);
      const o = obj(colOpts[p.name]);
      const v = c?.values[i] ?? null;
      cells.push(c === undefined ? "" : formatCell(v, c, typeof o["format"] === "string" ? o["format"] : undefined));
      const num = typeof v === "number" ? v : Number.NaN;
      if (heatCols.includes(p.name)) heat.push(sequential ? (Number.isFinite(num) ? Math.max(0, Math.min(3, Math.round((num / scale) * 3))) : 0) : heatStep(num - mid, scale));
      else heat.push(null);
      tone.push(o["tone"] === "signed" && Number.isFinite(num) ? Math.sign(num) : 0);
    }
    rows.push({ cells, heat, tone });
  }
  const selected = selectedKey === undefined || selectedKey === "" ? -1 : keys.slice(0, n).indexOf(selectedKey);
  return { cols, rows, selected, total: t.rows };
}

/** The selected key of a table output: render `selected`, else the select param's value or effective value. */
function selectedKeyOf(t: DecodedTable, selectParam: string | undefined, params: Readonly<Record<string, unknown>>): string | undefined {
  const ro = renderOptions(t.metadata);
  if (typeof ro["selected"] === "string" && ro["selected"] !== "") return ro["selected"];
  if (selectParam === undefined) return undefined;
  const v = params[selectParam];
  if (typeof v === "string" && v !== "") return v;
  return effectiveParamsMeta(t.metadata)?.[selectParam];
}

/** Series of a chart output from its render `series` (colour token, dash, fill), downsampled by `idx`. */
function seriesOf(t: DecodedTable, idx: readonly number[], fallback: string): MiniSeries[] {
  const ro = renderOptions(t.metadata);
  const list = Array.isArray(ro["series"]) ? (ro["series"] as unknown[]).map(obj) : [];
  return list
    .filter((s) => typeof s["column"] === "string" && col(t, s["column"]) !== undefined && s["type"] !== "band")
    .map((s, k): MiniSeries => {
      const dash = s["dash"] === "dashed" || s["dashed"] === true ? "dashed" : s["dash"] === "dotted" ? "dotted" : undefined;
      const fill = s["fill"] === true || s["type"] === "area";
      return {
        label: str(s["label"], str(s["column"])),
        colour: str(s["color"], k === 0 ? fallback : `series-${k + 1}`),
        ys: sampled(nums(t, str(s["column"])), idx),
        ...(dash !== undefined ? { dash } : {}),
        ...(fill ? { fill: true } : {}),
      };
    });
}

function lastDateOf(...tables: readonly DecodedTable[]): string | null {
  let last = Number.NEGATIVE_INFINITY;
  for (const t of tables) for (const c of t.columns) if (c.temporal) for (const v of c.values) if (typeof v === "number" && v > last) last = v;
  return Number.isFinite(last) ? new Date(last).toISOString().slice(0, 10) : null;
}

// ---- Runs ----

interface Run {
  readonly asOf: string;
  readonly params: Readonly<Record<string, unknown>>;
  readonly out: (id: string) => DecodedTable;
  readonly title: (id: string) => string;
  readonly selectParam: (id: string) => string | undefined;
}

/** Runs a sample exactly as the host's first run on the demo client does. */
export function defaultRun(code: string): Run {
  const app = findDemoApp(code);
  if (app === undefined) throw new Error(`unknown sample ${code}`);
  const params = initialValues(app.spec);
  const asOfParam = app.spec.params.find((p) => p.kind === "AsOf");
  const runAsOf = asOfParam !== undefined && typeof params[asOfParam.id] === "string" ? (params[asOfParam.id] as string) : "now";
  const asOf = runAsOf === "now" ? DEMO_AS_OF : runAsOf;
  const run = app.generate(params, { seed: DEMO_BASE_SEED + app.appIndex, asOf });
  const decoded = new Map<string, DecodedTable>();
  const out = (id: string): DecodedTable => {
    let t = decoded.get(id);
    if (t === undefined) {
      const o = run.outputs.find((x) => x.id === id);
      if (o === undefined) throw new Error(`${code}: no output ${id}`);
      t = decodeArrow(o.arrow);
      decoded.set(id, t);
    }
    return t;
  };
  const spec = (id: string) => app.spec.outputs.find((o) => o.id === id);
  return { asOf, params, out, title: (id) => spec(id)?.title ?? id, selectParam: (id) => spec(id)?.select_param ?? undefined };
}

function fscore(): FscoreThumb {
  const r = defaultRun("FSCORE");
  const t = r.out("final");
  const table = miniTable(
    t,
    [
      { name: "rank", w: 0.45 },
      { name: "security", w: 1.9 },
      { name: "ticker", w: 0.8 },
      { name: "sector", w: 1.5 },
      { name: "final", w: 0.85 },
      { name: "value", w: 0.85 },
      { name: "quality", w: 0.85 },
      { name: "momentum", w: 0.85 },
      { name: "growth", w: 0.85 },
    ],
    selectedKeyOf(t, r.selectParam("final"), r.params),
  );
  return { asOf: r.asOf, lastDate: null, title: r.title("final"), table };
}

function oscbt(): OscbtThumb {
  const r = defaultRun("OSCBT");
  const k = r.out("kde");
  const ko = renderOptions(k.metadata);
  const x = nums(k, "x");
  const view = Array.isArray(ko["xRange"]) && ko["xRange"].length === 2 ? [Number(ko["xRange"][0]), Number(ko["xRange"][1])] : [Math.min(...x), Math.max(...x)];
  // The app clips the density to its view: keep the grid points inside it (plus one either side).
  const inView = x.map((v, i) => [v, i] as const).filter(([v]) => v >= (view[0] ?? 0) && v <= (view[1] ?? 0)).map(([, i]) => i);
  const from = Math.max(0, (inView[0] ?? 0) - 1);
  const to = Math.min(x.length - 1, (inView[inView.length - 1] ?? x.length - 1) + 1);
  const idx = sampleIdx(to - from + 1, SERIES_POINTS).map((i) => i + from);
  const guides = Array.isArray(ko["xGuides"]) ? (ko["xGuides"] as unknown[]).map(obj) : [];
  const b = r.out("sector_vs_bench");
  const bo = renderOptions(b.metadata);
  const bGuides = Array.isArray(bo["guides"]) ? (bo["guides"] as unknown[]).map(obj) : [];
  const barSeries = (Array.isArray(bo["series"]) ? (bo["series"] as unknown[]).map(obj) : []).map(
    (s, i): MiniSeries => ({ label: str(s["label"], str(s["column"])), colour: str(s["color"], `series-${i + 1}`), ys: nums(b, str(s["column"])).map(r4) }),
  );
  return {
    asOf: r.asOf,
    lastDate: null,
    kdeTitle: r.title("kde"),
    barsTitle: r.title("sector_vs_bench"),
    kde: {
      x: idx.map((i) => r4(x[i] ?? Number.NaN) ?? 0),
      series: seriesOf(k, idx, "series-1"),
      view: [r4(view[0] ?? 0) ?? 0, r4(view[1] ?? 0) ?? 0],
      guide: typeof guides[0]?.["value"] === "number" ? r4(guides[0]["value"]) : null,
    },
    bars: { categories: strs(b, "category"), series: barSeries, guide: typeof bGuides[0]?.["value"] === "number" ? r4(bGuides[0]["value"]) : null },
  };
}

function bondrv(): BondrvThumb {
  const r = defaultRun("BONDRV");
  const zm = r.out("zmatrix");
  const zo = renderOptions(zm.metadata);
  const colOpts = obj(zo["columns"]);
  const bonds = strs(zm, "bond");
  const labels = bonds.map((b) => str(obj(colOpts[b])["label"], b));
  const heatRaw = obj(zo["heat"]);
  const range = typeof heatRaw["range"] === "number" ? heatRaw["range"] : 3;
  const z = bonds.map((_, i) => bonds.map((b) => r4(nums(zm, b)[i] ?? Number.NaN)));
  const steps = z.map((row) => row.map((v) => (v === null ? null : heatStep(v, range))));
  const [selA, selB] = str(zo["selected"]).split("|");
  const sp = r.out("pair_spread");
  const pz = r.out("pair_z");
  const idx = sampleIdx(sp.rows, SERIES_POINTS);
  const zIdx = sampleIdx(pz.rows, SERIES_POINTS);
  const zSeries = seriesOf(pz, zIdx, "series-4")[0] ?? { label: "z", colour: "series-4", ys: [] };
  return {
    asOf: r.asOf,
    lastDate: lastDateOf(sp, pz),
    matrixTitle: r.title("zmatrix"),
    matrix: { labels, z, steps, selected: [bonds.indexOf(selA ?? ""), bonds.indexOf(selB ?? "")] },
    spreadTitle: r.title("pair_spread"),
    spread: seriesOf(sp, idx, "series-1"),
    zTitle: r.title("pair_z"),
    z: zSeries,
  };
}

function eqrv(): EqrvThumb {
  const r = defaultRun("EQRV");
  const m = r.out("members");
  const table = miniTable(
    m,
    [
      { name: "security", w: 1.7 },
      { name: "sector", w: 1.3 },
      { name: "metric", w: 0.8 },
      { name: "z_own", w: 0.9 },
      { name: "z_sector", w: 0.9 },
    ],
    selectedKeyOf(m, r.selectParam("members"), r.params),
  );
  const h = r.out("history");
  const idx = sampleIdx(h.rows, SERIES_POINTS);
  const pick = (name: string): Num[] => sampled(nums(h, name), idx);
  return {
    asOf: r.asOf,
    lastDate: lastDateOf(h),
    tableTitle: r.title("members"),
    table,
    historyTitle: r.title("history"),
    history: { metric: pick("metric"), mean: pick("own_mean"), upper: pick("upper"), lower: pick("lower"), sector: pick("sector_median") },
  };
}

function ecodash(): EcodashThumb {
  const r = defaultRun("ECODASH");
  const map = r.out("map");
  const mo = renderOptions(map.metadata);
  const fmt = str(mo["format"], "num1");
  const country = r.params["country"];
  const s = r.out("series");
  const idx = sampleIdx(s.rows, SERIES_POINTS);
  const t = r.out("table");
  const table = miniTable(
    t,
    [
      { name: "iso3", w: 0.8 },
      { name: "country", w: 1.9 },
      { name: "latest", w: 1 },
      { name: "change", w: 1 },
    ],
    selectedKeyOf(t, r.selectParam("table"), r.params),
  );
  return {
    asOf: r.asOf,
    lastDate: lastDateOf(map, s, t),
    mapTitle: r.title("map"),
    map: {
      iso3: strs(map, "iso3").map((x) => x.toUpperCase()),
      values: nums(map, "value").map(r4),
      diverging: mo["scale"] === "diverging",
      mid: typeof mo["mid"] === "number" ? mo["mid"] : 0,
      unit: str(mo["unit"]),
      dp: fmt === "num2" ? 2 : fmt === "num0" || fmt === "int" ? 0 : 1,
      legendTitle: str(mo["legendTitle"]),
      selected: typeof country === "string" ? country.toUpperCase() : "",
    },
    seriesTitle: r.title("series"),
    series: seriesOf(s, idx, "series-1"),
    tableTitle: r.title("table"),
    table,
  };
}

function techa(): TechaThumb {
  const r = defaultRun("TECHA");
  const t = r.out("chart");
  const n = t.rows;
  // The app fits the whole window: aggregate it into at most SERIES_POINTS bars (open of the first
  // day, high / low over the bucket, close / indicators of the last day, summed volume).
  const buckets = Math.min(n, SERIES_POINTS);
  const edges = Array.from({ length: buckets + 1 }, (_, k) => Math.round((k * n) / buckets));
  const o = nums(t, "open");
  const h = nums(t, "high");
  const l = nums(t, "low");
  const c = nums(t, "close");
  const v = nums(t, "volume");
  const last = (xs: readonly number[]) => edges.slice(1).map((e) => r4(xs[e - 1] ?? Number.NaN));
  const bars = {
    o: edges.slice(0, -1).map((e) => r4(o[e] ?? Number.NaN)),
    h: edges.slice(1).map((e, k) => r4(Math.max(...h.slice(edges[k] ?? 0, e).filter(Number.isFinite)))),
    l: edges.slice(1).map((e, k) => r4(Math.min(...l.slice(edges[k] ?? 0, e).filter(Number.isFinite)))),
    c: last(c),
    v: edges.slice(1).map((e, k) => r4(v.slice(edges[k] ?? 0, e).filter(Number.isFinite).reduce((a, b) => a + b, 0))),
    fast: last(nums(t, "sma_fast")),
    slow: last(nums(t, "sma_slow")),
    upper: last(nums(t, "bb_upper")),
    lower: last(nums(t, "bb_lower")),
    rsi: last(nums(t, "rsi")),
    macd: last(nums(t, "macd")),
    signal: last(nums(t, "macd_signal")),
    hist: last(nums(t, "macd_hist")),
  };
  return { asOf: r.asOf, lastDate: lastDateOf(t), title: r.title("chart"), bars };
}

function earnmon(): EarnmonThumb {
  const r = defaultRun("EARNMON");
  const t = r.out("reporters");
  const table = miniTable(
    t,
    [
      { name: "security", w: 1.6 },
      { name: "surprise", w: 1.1 },
      { name: "reaction", w: 1.1 },
      { name: "value", w: 0.75, label: "Val" },
      { name: "quality", w: 0.75, label: "Qual" },
      { name: "momentum", w: 0.75, label: "Mom" },
    ],
    selectedKeyOf(t, r.selectParam("reporters"), r.params),
  );
  const b = r.out("by_sector");
  return {
    asOf: r.asOf,
    lastDate: lastDateOf(t),
    pendingTitle: r.title("bubble"),
    tableTitle: r.title("reporters"),
    table,
    barsTitle: r.title("by_sector"),
    bars: { categories: strs(b, "category"), values: nums(b, "median_reaction").map(r4) },
  };
}

const BUILDERS: { readonly [K in ThumbCode]: () => ThumbFixture[K] } = { FSCORE: fscore, OSCBT: oscbt, BONDRV: bondrv, EQRV: eqrv, ECODASH: ecodash, TECHA: techa, EARNMON: earnmon };

/** The whole fixture, in card order. */
export function buildThumbFixture(): ThumbFixture {
  const out: Record<string, unknown> = {};
  for (const code of THUMB_CODES) out[code] = BUILDERS[code]();
  return out as unknown as ThumbFixture;
}

/** Fixture file text: one sample per line (stable diffs), trailing newline. */
export function serializeThumbFixture(f: ThumbFixture): string {
  return `{\n${THUMB_CODES.map((c) => `  ${JSON.stringify(c)}: ${JSON.stringify(f[c])}`).join(",\n")}\n}\n`;
}
