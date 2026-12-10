// Quant II panels (PersonalBB parity batch Q): REGM, RMAP, RRG, PAIR, TSCR, HYPO, OBT, BENCH and FCTR. Every number
// comes from the host's `sentinel_core::quant` kernels over the stored raw daily bars (`fetch_dataset_arrow`, as of
// now); the panel only lays out tables, charts and statements (S4). NEFIN and FAMA are board specs (specs.ts).
import type { WidgetMountContext } from "../../registry/contracts";
import { DataTable, type Column } from "../../ui/DataTable";
import { DASH, fmtNumber, toneOf } from "../../ui/format";
import { KeyValue, type KeyValueRow } from "../../ui/KeyValue";
import { block } from "../equities/shared";
import { jNum, jStr, line, type Decoded, type Json } from "../charts/data";
import { field, mountChartPanel, type Mounted, type PanelApi } from "../charts/frame";
import { chartDrawn, lastDate, lastDateMs, note, otherInput, pctOf, rawNote, seg, shareOf, span, toolbarOf, withFrom, WINDOWS, type Window } from "../charts/views";
import { num, str, type Row } from "../monitors/data/arrow";

export type Listing = { figi: string; display: string };

// ---- shared -------------------------------------------------------------------------------------------------

export type Kind = "text" | "num" | "int" | "pct" | "signedPct" | "p";
export type Col = readonly [id: string, header: string, kind?: Kind, dp?: number];

const fx = (v: number | null, dp = 3): string => (v === null ? DASH : fmtNumber(v, { dp }));
export const pval = (v: number | null): string => (v === null ? DASH : v < 0.0001 ? "<0.0001" : fmtNumber(v, { dp: 4 }));

/** Text of a cell of `kind` (host values: fractions for `pct` / `signedPct`). */
export function cell(v: unknown, kind: Kind = "num", dp = 2): string {
  if (kind === "text") return typeof v === "string" && v !== "" ? v : DASH;
  const n = typeof v === "number" && Number.isFinite(v) ? v : null;
  if (n === null) return DASH;
  switch (kind) {
    case "int":
      return fmtNumber(n, { dp: 0 });
    case "pct":
      return shareOf(n);
    case "signedPct":
      return pctOf(n, dp);
    case "p":
      return pval(n);
    default:
      return fmtNumber(n, { dp });
  }
}

/** A DataTable of `rows` with `cols` (numbers right-aligned, signed % toned). */
export function grid(cols: readonly Col[], rows: readonly Row[], label?: (id: string, v: unknown) => string | null): ReturnType<typeof DataTable<Row>> {
  const indexed = rows.map((r, i) => ({ ...r, __i: i }) as Row);
  const columns: Column<Row>[] = cols.map(([id, header, kind = "num", dpOf]) => {
    const dp = dpOf ?? (kind === "signedPct" ? 1 : 2);
    return {
    id,
    header,
    align: kind === "text" ? "left" : "right",
    value: (r) => (kind === "text" ? (label?.(id, r[id]) ?? str(r[id])) : num(r[id])),
    render: (r) => span(label?.(id, r[id]) ?? cell(r[id], kind, dp)),
      ...(kind === "signedPct" ? { tone: (r: Row) => toneOf(num(r[id])) } : {}),
    };
  });
  return DataTable<Row>({ columns, rows: indexed, rowKey: (r) => String(num(r["__i"]) ?? 0), size: "xs" });
}

function kv(rows: KeyValueRow[]): ReturnType<typeof KeyValue> {
  return KeyValue({ dense: true, groups: [{ rows }] });
}

const nameOf = (names: ReadonlyMap<string, string>, k: string | null): string => (k === null ? DASH : names.get(k) ?? k);
const namesOf = (list: readonly Listing[]): Map<string, string> => new Map(list.map((l) => [l.figi, l.display]));
const figis = (list: readonly Listing[]): string => list.map((l) => l.figi).join(",");

function missingNote(st: Json, names: ReadonlyMap<string, string>): HTMLElement[] {
  const m = Array.isArray(st["missing"]) ? (st["missing"] as unknown[]).map((x) => nameOf(names, String(x))) : [];
  return m.length === 0 ? [] : [note(`Not synced yet: ${m.join(", ")}. They appear after their first sync.`)];
}

/** Resolves the typed modifier at mount so `RRG PETR4 B3, VALE3 B3` reads at once. */
function resolveInitial(api: PanelApi, text: string | undefined, set: (ids: Listing[]) => void): void {
  const parts = (text ?? "").split(",").map((t) => t.trim()).filter((t) => t !== "");
  if (parts.length === 0) return;
  void Promise.all(parts.map((t) => api.addListing(t))).then((res) => {
    if (!api.alive()) return;
    set(res.filter((r): r is Listing => "figi" in r));
    api.reread();
  });
}

function withSecurity(ctx: WidgetMountContext, figi: string, others: readonly Listing[]): Listing[] {
  const own = figi === "" ? [] : [{ figi, display: ctx.symbolDisplay ?? figi }];
  return [...own, ...others.filter((o) => o.figi !== figi)];
}

const own = (ctx: WidgetMountContext): Listing | null => (ctx.canonicalFigi === undefined ? null : { figi: ctx.canonicalFigi, display: ctx.symbolDisplay ?? ctx.canonicalFigi });

/** A mounted DataTable / KeyValue owned by a draw (destroyed on teardown). */
type Owned = { el: HTMLElement; destroy(): void };
function drawnTables(el: HTMLElement, parts: (Owned | HTMLElement)[], detail: string, knownAtMs: number | null) {
  const owned = parts.filter((p): p is Owned => !(p instanceof HTMLElement));
  el.append(...parts.map((p) => (p instanceof HTMLElement ? p : p.el)));
  return { teardown: () => owned.forEach((o) => o.destroy()), detail, knownAtMs };
}
/** An SVG inside a div, for `block`. */
function boxed(svg: SVGSVGElement): HTMLElement {
  const d = document.createElement("div");
  d.className = "qq-svg";
  d.append(svg);
  return d;
}
const titled = (title: string, t: Owned): Owned => ({ el: block(title, t.el), destroy: () => t.destroy() });

type K = "2" | "3" | "4";
type RFreq = "D" | "W";
const RFREQ_LABELS = { D: "Daily", W: "Weekly" };
const YEARS = ["3", "5", "10", "20", "MAX"] as const;
type Years = (typeof YEARS)[number];
const YEARS_LABELS = { "3": "3Y", "5": "5Y", "10": "10Y", "20": "20Y", MAX: "Max" };

// ---- REGM ---------------------------------------------------------------------------------------------------

export function mountRegm(container: HTMLElement, ctx: WidgetMountContext): Mounted {
  let k: K = "3";
  let freq: RFreq = "D";
  let years: Years = "10";
  return mountChartPanel(container, ctx, {
    className: "qq qq-regm",
    noun: "Market regimes",
    needsSecurity: true,
    emptyRest: "Too few stored sessions for this model (about 30 returns per state).",
    query(figi) {
      const params = { k, freq, years };
      return [
        { dataset: "regm.path", key: figi, params },
        { dataset: "regm.states", key: figi, params },
        { dataset: "regm.segments", key: figi, params },
      ];
    },
    toolbar(api) {
      return toolbarOf(
        seg<K>(["2", "3", "4"], k, (x) => ((k = x), api.reread()), { "2": "2 states", "3": "3 states", "4": "4 states" }),
        seg<RFreq>(["D", "W"], freq, (x) => ((freq = x), api.reread()), RFREQ_LABELS),
        seg<Years>(YEARS, years, (x) => ((years = x), api.reread()), YEARS_LABELS),
      );
    },
    draw([p, s, g], el) {
      if (p === undefined) return null;
      const st = p.status;
      const stats = kv([
        { key: "Current regime", value: jStr(st["current_label"]) ?? DASH },
        { key: "Since", value: `${jStr(st["since"]) ?? DASH} (${jNum(st["periods"]) ?? 0} periods)` },
        { key: "Return in regime", value: pctOf(jNum(st["seg_ret"])), tone: toneOf(jNum(st["seg_ret"])) },
        { key: "Log-likelihood", value: fx(jNum(st["ll"]), 1) },
        { key: "AIC / BIC", value: `${fx(jNum(st["aic"]), 1)} / ${fx(jNum(st["bic"]), 1)}` },
        { key: "EM iterations", value: `${jNum(st["iterations"]) ?? 0}${st["converged"] === true ? "" : " (not converged)"}` },
        { key: "Returns", value: String(jNum(st["n"]) ?? 0) },
      ]);
      const states = grid(
        [
          ["label", "Regime", "text"],
          ["mu_ann", "μ ann.", "signedPct"],
          ["sigma_ann", "σ ann.", "pct"],
          ["share", "Share", "pct"],
          ["exp_days", "Exp. stay", "num", 1],
          ["segments", "Spells", "int"],
          ["avg_days", "Avg spell", "num", 1],
          ["prob_now", "P(now)", "pct"],
        ],
        s?.rows ?? [],
      );
      const segs = grid(
        [
          ["from", "From", "text"],
          ["to", "To", "text"],
          ["label", "Regime", "text"],
          ["periods", "Periods", "int"],
          ["ret", "Return", "signedPct"],
        ],
        (g?.rows ?? []).slice(0, 40),
      );
      const series = [
        { spec: { id: "close", title: "Close", token: "accent" as const, width: 2 as const, pane: 0 }, points: line(p.rows, "close") },
        { spec: { id: "state", title: "State (display index)", token: "series-2" as const, pane: 1 }, points: line(p.rows, "state") },
        { spec: { id: "prob", title: "P(state)", token: "series-3" as const, pane: 2 }, points: line(p.rows, "prob") },
      ];
      const extra = [stats.el, block("States", states.el), block("Recent spells", segs.el), note("Gaussian hidden Markov model of log returns (k-means seed, Baum–Welch, Viterbi path), fitted on the whole sample: the map describes, it does not forecast."), rawNote(st)];
      const drawn = chartDrawn(el, series, extra, `${k} states · ${RFREQ_LABELS[freq]} · to ${lastDate(p.rows)}`, lastDateMs(p.rows), { className: "cj-chart--tall" });
      return { ...drawn, teardown: () => (drawn.teardown(), stats.destroy(), states.destroy(), segs.destroy()) };
    },
  });
}

// ---- RMAP ---------------------------------------------------------------------------------------------------

const SPANS = ["3M", "6M", "12M", "24M", "60M"] as const;
type Span = (typeof SPANS)[number];

/** Lane runs as rows of coloured blocks (one row per listing, widths by days). */
export function lanesSvg(rows: readonly Row[], names: ReadonlyMap<string, string>): SVGSVGElement {
  const NS = "http://www.w3.org/2000/svg";
  const keys = [...new Set(rows.map((r) => str(r["key"])).filter((k): k is string => k !== null))];
  const W = 640;
  const L = 120;
  const RH = 18;
  const svg = document.createElementNS(NS, "svg");
  svg.setAttribute("viewBox", `0 0 ${W} ${Math.max(1, keys.length) * RH + 4}`);
  svg.setAttribute("class", "qq-lanes");
  const ms = (d: string | null): number => (d === null ? NaN : Date.parse(`${d}T00:00:00Z`));
  const all = rows.flatMap((r) => [ms(str(r["from"])), ms(str(r["to"]))]).filter(Number.isFinite);
  if (all.length === 0) return svg;
  const [t0, t1] = [Math.min(...all), Math.max(...all) + 86_400_000];
  const sx = (t: number): number => L + ((t - t0) / (t1 - t0)) * (W - L - 4);
  keys.forEach((k, i) => {
    const label = document.createElementNS(NS, "text");
    label.setAttribute("x", "2");
    label.setAttribute("y", String(i * RH + 13));
    label.setAttribute("class", "qq-lanes__label");
    label.textContent = nameOf(names, k);
    svg.append(label);
    for (const r of rows.filter((x) => str(x["key"]) === k)) {
      const a = sx(ms(str(r["from"])));
      const b = sx(ms(str(r["to"])) + 86_400_000);
      const rect = document.createElementNS(NS, "rect");
      rect.setAttribute("x", a.toFixed(1));
      rect.setAttribute("y", String(i * RH + 2));
      rect.setAttribute("width", Math.max(1, b - a).toFixed(1));
      rect.setAttribute("height", String(RH - 4));
      rect.setAttribute("class", `qq-lanes__run qq-state--${(str(r["label"]) ?? "").toLowerCase().replace(/\s+/g, "")}`);
      const title = document.createElementNS(NS, "title");
      title.textContent = `${nameOf(names, k)}: ${str(r["label"]) ?? DASH} ${str(r["from"]) ?? ""} → ${str(r["to"]) ?? ""}`;
      rect.append(title);
      svg.append(rect);
    }
  });
  return svg;
}

export function mountRmap(container: HTMLElement, ctx: WidgetMountContext): Mounted {
  let members: Listing[] = [];
  let k: K = "3";
  let span_: Span = "12M";
  let list: Listing[] = [];
  return mountChartPanel(container, ctx, {
    className: "qq qq-rmap",
    noun: "Regime map",
    needsSecurity: false,
    emptyRest: "No listing of the map has stored bars yet.",
    query(figi) {
      list = withSecurity(ctx, figi, members).slice(0, 24);
      if (list.length === 0) return { lead: "Regime map needs a list.", rest: "Type up to 24 listings in the toolbar (e.g. BOVA11 B3, PETR4 B3, VALE3 B3) and press Enter." };
      const params = { members: figis(list), k, span: span_ };
      return [
        { dataset: "rmap.assets", key: "*", params },
        { dataset: "rmap.lanes", key: "*", params },
      ];
    },
    toolbar(api) {
      const input = otherInput(api, "List", "BOVA11 B3, PETR4 B3, VALE3 B3", ctx.modifier ?? "", (ids) => ((members = ids), api.reread()), true);
      resolveInitial(api, ctx.modifier, (ids) => (members = ids));
      return toolbarOf(input, seg<K>(["2", "3", "4"], k, (x) => ((k = x), api.reread()), { "2": "2 states", "3": "3 states", "4": "4 states" }), seg<Span>(SPANS, span_, (x) => ((span_ = x), api.reread())));
    },
    draw([a, l], el) {
      if (a === undefined) return null;
      const names = namesOf(list);
      const t = grid(
        [
          ["key", "Asset", "text"],
          ["regime", "Regime", "text"],
          ["prob", "P", "pct"],
          ["since", "Since", "text"],
          ["periods", "Periods", "int"],
          ["seg_ret", "Return in regime", "signedPct"],
          ["mu_ann", "μ ann.", "signedPct"],
          ["sigma_ann", "σ ann.", "pct"],
          ["vol_state", "Vol state", "text"],
          ["vol_sigma", "σ next", "pct"],
          ["vol_pct", "σ pctile", "num", 0],
          ["vol_spell", "Vol spell", "int"],
        ],
        a.rows,
        (id, v) => (id === "key" ? nameOf(names, typeof v === "string" ? v : null) : null),
      );
      const lanes = block(`Regime lanes since ${jStr(a.status["since"]) ?? DASH}`, boxed(lanesSvg(l?.rows ?? [], names)));
      const short = Array.isArray(a.status["short"]) ? (a.status["short"] as unknown[]).map((x) => nameOf(names, String(x))) : [];
      const parts = [titled("Assets", t), lanes, ...(short.length > 0 ? [note(`Too short for the model: ${short.join(", ")}.`)] : []), ...missingNote(a.status, names), note("Each asset's own hidden Markov regime (REGM) and GARCH volatility state (VOLS), fitted on its whole stored history."), rawNote(a.status)];
      return drawnTables(el, parts, `${a.rows.length} assets · ${k} states · ${span_}`, null);
    },
  });
}

// ---- RRG ----------------------------------------------------------------------------------------------------

/** The rotation graph: quadrants around (100, 100), each listing's tail ending in a dot. */
export function rrgSvg(rows: readonly Row[], names: ReadonlyMap<string, string>): SVGSVGElement {
  const NS = "http://www.w3.org/2000/svg";
  const W = 420;
  const P = 24;
  const svg = document.createElementNS(NS, "svg");
  svg.setAttribute("viewBox", `0 0 ${W} ${W}`);
  svg.setAttribute("class", "qq-rrg");
  const xs = rows.map((r) => num(r["ratio"])).filter((v): v is number => v !== null);
  const ys = rows.map((r) => num(r["mom"])).filter((v): v is number => v !== null);
  if (xs.length === 0) return svg;
  const span_ = Math.max(1, ...xs.map((v) => Math.abs(v - 100)), ...ys.map((v) => Math.abs(v - 100))) * 1.1;
  const sx = (v: number): number => P + ((v - (100 - span_)) / (2 * span_)) * (W - 2 * P);
  const sy = (v: number): number => W - P - ((v - (100 - span_)) / (2 * span_)) * (W - 2 * P);
  const quads: [string, number, number][] = [
    ["Leading", W - P - 4, P + 12],
    ["Weakening", W - P - 4, W - P - 4],
    ["Lagging", P + 4, W - P - 4],
    ["Improving", P + 4, P + 12],
  ];
  for (const [name, x, y] of quads) {
    const t = document.createElementNS(NS, "text");
    t.setAttribute("x", String(x));
    t.setAttribute("y", String(y));
    t.setAttribute("text-anchor", x > W / 2 ? "end" : "start");
    t.setAttribute("class", `qq-rrg__quad qq-rrg__quad--${name.toLowerCase()}`);
    t.textContent = name;
    svg.append(t);
  }
  for (const [x1, y1, x2, y2] of [
    [sx(100), P, sx(100), W - P],
    [P, sy(100), W - P, sy(100)],
  ]) {
    const l = document.createElementNS(NS, "line");
    l.setAttribute("x1", String(x1));
    l.setAttribute("y1", String(y1));
    l.setAttribute("x2", String(x2));
    l.setAttribute("y2", String(y2));
    l.setAttribute("class", "qq-rrg__axis");
    svg.append(l);
  }
  const keys = [...new Set(rows.map((r) => str(r["key"])).filter((k): k is string => k !== null))];
  keys.forEach((k, i) => {
    const pts = rows.filter((r) => str(r["key"]) === k).flatMap((r) => {
      const x = num(r["ratio"]);
      const y = num(r["mom"]);
      return x === null || y === null ? [] : [{ x: sx(x), y: sy(y) }];
    });
    if (pts.length === 0) return;
    const path = document.createElementNS(NS, "path");
    path.setAttribute("d", pts.map((p, j) => `${j === 0 ? "M" : "L"}${p.x.toFixed(1)},${p.y.toFixed(1)}`).join(" "));
    path.setAttribute("class", `qq-rrg__tail qq-series--${(i % 6) + 1}`);
    svg.append(path);
    const last = pts[pts.length - 1];
    if (last === undefined) return;
    const dot = document.createElementNS(NS, "circle");
    dot.setAttribute("cx", last.x.toFixed(1));
    dot.setAttribute("cy", last.y.toFixed(1));
    dot.setAttribute("r", "3.5");
    dot.setAttribute("class", `qq-rrg__dot qq-series--${(i % 6) + 1}`);
    svg.append(dot);
    const label = document.createElementNS(NS, "text");
    label.setAttribute("x", (last.x + 5).toFixed(1));
    label.setAttribute("y", (last.y - 4).toFixed(1));
    label.setAttribute("class", "qq-rrg__label");
    label.textContent = nameOf(names, k);
    svg.append(label);
  });
  return svg;
}

export function mountRrg(container: HTMLElement, ctx: WidgetMountContext): Mounted {
  let members: Listing[] = [];
  let bench: Listing | null = null;
  let freq: RFreq = "W";
  let tail = "8";
  let window: Window = "3Y";
  let list: Listing[] = [];
  return mountChartPanel(container, ctx, {
    className: "qq qq-rrg",
    noun: "Relative rotation",
    needsSecurity: false,
    emptyRest: "The listings share too few sessions with the benchmark.",
    query(figi) {
      list = withSecurity(ctx, figi, members).slice(0, 30);
      if (list.length === 0 || bench === null) return { lead: "Relative rotation needs a benchmark and a list.", rest: "Type the benchmark (e.g. BOVA11 B3) and the listings (e.g. PETR4 B3, VALE3 B3, ITUB4 B3) in the toolbar." };
      const params = withFrom(window, { members: figis(list), bench: bench.figi, freq, tail });
      return [
        { dataset: "rrg.tails", key: "*", params },
        { dataset: "rrg.summary", key: "*", params },
      ];
    },
    toolbar(api) {
      const b = otherInput(api, "Bench", "BOVA11 B3", "", (ids) => ((bench = ids[0] ?? null), api.reread()), false);
      const input = otherInput(api, "List", "PETR4 B3, VALE3 B3", ctx.modifier ?? "", (ids) => ((members = ids), api.reread()), true);
      resolveInitial(api, ctx.modifier, (ids) => (members = ids));
      return toolbarOf(
        b,
        input,
        seg<RFreq>(["W", "D"], freq, (x) => ((freq = x), api.reread()), RFREQ_LABELS),
        seg<string>(["4", "8", "13", "26"], tail, (x) => ((tail = x), api.reread()), { "4": "Tail 4", "8": "Tail 8", "13": "Tail 13", "26": "Tail 26" }),
        seg<Window>(WINDOWS, window, (x) => ((window = x), api.reread())),
      );
    },
    draw([t, s], el) {
      if (t === undefined) return null;
      const names = namesOf([...list, ...(bench === null ? [] : [bench])]);
      const sum = grid(
        [
          ["key", "Security", "text"],
          ["quadrant", "Quadrant", "text"],
          ["ratio", "RS-Ratio", "num", 2],
          ["mom", "RS-Mom", "num", 2],
          ["periods", "Periods", "int"],
          ["heading", "Heading °", "num", 0],
          ["speed", "Speed", "num", 2],
          ["rel_4w", "Rel 4w", "signedPct"],
          ["rel_13w", "Rel 13w", "signedPct"],
          ["rel_52w", "Rel 52w", "signedPct"],
        ],
        s?.rows ?? [],
        (id, v) => (id === "key" ? nameOf(names, typeof v === "string" ? v : null) : null),
      );
      const parts = [block(`Rotation vs ${bench?.display ?? DASH}`, boxed(rrgSvg(t.rows, names))), titled("Summary", sum), ...missingNote(t.status, names), note("RS = 100·P/B on common dates; RS-Ratio and RS-Momentum are 100 + z-scores over the trailing window."), rawNote(t.status)];
      return drawnTables(el, parts, `${list.length} listings · ${RFREQ_LABELS[freq]} · window ${jNum(t.status["window"]) ?? ""}`, lastDateMs(t.rows));
    },
  });
}

// ---- PAIR ---------------------------------------------------------------------------------------------------

type PairView = "pair" | "scan";

export function mountPair(container: HTMLElement, ctx: WidgetMountContext): Mounted {
  let others: Listing[] = [];
  let window: Window = "5Y";
  let entry = "2";
  let list: Listing[] = [];
  return mountChartPanel(container, ctx, {
    className: "qq qq-pair",
    noun: "Pairs",
    needsSecurity: false,
    emptyRest: "The two listings share fewer than 120 stored sessions.",
    query(figi) {
      list = withSecurity(ctx, figi, others).slice(0, 20);
      const view: PairView = list.length > 2 ? "scan" : "pair";
      if (list.length < 2) return { lead: "Pairs needs two listings.", rest: "Type the other listing in the toolbar (e.g. VALE3 B3); three or more scan every pair." };
      if (view === "scan") return [{ dataset: "pair.scan", key: "*", params: withFrom(window, { members: figis(list) }) }];
      const [a, b] = list;
      if (a === undefined || b === undefined) return [];
      const params = withFrom(window, { other: b.figi, entry, exit: "0.5" });
      return [
        { dataset: "pair.series", key: a.figi, params },
        { dataset: "pair.trades", key: a.figi, params },
      ];
    },
    toolbar(api) {
      const input = otherInput(api, "vs", "VALE3 B3", ctx.modifier ?? "", (ids) => ((others = ids.slice(0, 19)), api.reread()), true);
      resolveInitial(api, ctx.modifier, (ids) => (others = ids.slice(0, 19)));
      return toolbarOf(input, seg<string>(["1.5", "2", "2.5"], entry, (x) => ((entry = x), api.reread()), { "1.5": "Entry 1.5σ", "2": "Entry 2σ", "2.5": "Entry 2.5σ" }), seg<Window>(WINDOWS, window, (x) => ((window = x), api.reread())));
    },
    draw([d, tr], el) {
      if (d === undefined) return null;
      const names = namesOf(list);
      if ("p_raw" in (d.rows[0] ?? {})) {
        const t = grid(
          [
            ["a", "A", "text"],
            ["b", "B", "text"],
            ["p", "p (×2)", "p"],
            ["tau", "τ", "num", 2],
            ["half_life", "Half-life", "num", 1],
            ["beta", "β", "num", 3],
            ["z_now", "z now", "num", 2],
            ["rho", "ρ returns", "num", 2],
            ["n", "n", "int"],
          ],
          d.rows,
          (id, v) => (id === "a" || id === "b" ? nameOf(names, typeof v === "string" ? v : null) : null),
        );
        return drawnTables(el, [titled("Engle–Granger scan (best direction of each pair)", t), ...missingNote(d.status, names), note("p is Bonferroni-adjusted for testing both directions; ranked by p, then half-life."), rawNote(d.status)], `${list.length} listings · ${d.rows.length} pairs`, null);
      }
      const st = d.status;
      const a = list[0]?.display ?? "A";
      const b = list[1]?.display ?? "B";
      const m = (x: unknown): Json => (typeof x === "object" && x !== null ? (x as Json) : {});
      const ins = m(st["ins"]);
      const oos = m(st["oos"]);
      const stats = kv([
        { key: `ln ${a} = α + β ln ${b}`, value: `α ${fx(jNum(st["alpha"]))} · β ${fx(jNum(st["beta"]))} · R² ${fx(jNum(st["r2"]))}` },
        { key: "Engle–Granger τ (p)", value: `${fx(jNum(st["tau"]), 2)} (p ${pval(jNum(st["eg_p"]))})`, tone: (jNum(st["eg_p"]) ?? 1) < 0.05 ? "accent" : "neutral" },
        { key: "Half-life", value: `${fx(jNum(st["half_life"]), 1)} sessions` },
        { key: "z now / signal", value: `${fx(jNum(st["z_now"]), 2)} · ${jStr(st["signal"]) ?? DASH}` },
        { key: "Out-of-sample τ (p)", value: `${fx(jNum(st["oos_tau"]), 2)} (p ${pval(jNum(st["oos_p"]))})` },
        { key: "In-sample total / Sharpe", value: `${pctOf(jNum(ins["total"]))} / ${fx(jNum(ins["sharpe"]), 2)}` },
        { key: "Out-of-sample total / Sharpe", value: `${pctOf(jNum(oos["total"]))} / ${fx(jNum(oos["sharpe"]), 2)}` },
        { key: "Split", value: jStr(st["split_date"]) ?? DASH },
      ]);
      const trades = grid(
        [
          ["entry", "Entry", "text"],
          ["exit", "Exit", "text"],
          ["side", "Side", "int"],
          ["days", "Days", "int"],
          ["ret", "Return", "signedPct"],
          ["sample", "Sample", "text"],
        ],
        tr?.rows ?? [],
      );
      const series = [
        { spec: { id: "a", title: `${a} (=100)`, token: "accent" as const, width: 2 as const, pane: 0 }, points: line(d.rows, "a") },
        { spec: { id: "b", title: `${b} (=100)`, token: "series-2" as const, pane: 0 }, points: line(d.rows, "b") },
        { spec: { id: "z", title: "Spread z", token: "series-3" as const, pane: 1 }, points: line(d.rows, "z") },
        { spec: { id: "eq", title: "Back-test equity", token: "series-4" as const, pane: 2 }, points: line(d.rows, "equity") },
      ];
      const extra = [stats.el, block("Trades", trades.el), note("Hedge ratio and test fitted in-sample; positions open beyond ±entry σ and close inside ±0.5σ. Not a recommendation."), rawNote(st)];
      const drawn = chartDrawn(el, series, extra, `${a} / ${b} · to ${lastDate(d.rows)}`, lastDateMs(d.rows), { className: "cj-chart--tall" });
      return { ...drawn, teardown: () => (drawn.teardown(), stats.destroy(), trades.destroy()) };
    },
  });
}

// ---- TSCR ---------------------------------------------------------------------------------------------------

export const TSCR_PRESETS = ["MA200", "BRK52", "RSI", "VOLX"] as const;

export function mountTscr(container: HTMLElement, ctx: WidgetMountContext): Mounted {
  let members: Listing[] = [];
  let conds = TSCR_PRESETS.join(";");
  let logic: "AND" | "OR" = "OR";
  let list: Listing[] = [];
  return mountChartPanel(container, ctx, {
    className: "qq qq-tscr",
    noun: "Technical screen",
    needsSecurity: false,
    emptyRest: "No listing of the list has stored bars yet.",
    query(figi) {
      list = withSecurity(ctx, figi, members).slice(0, 80);
      if (list.length === 0) return { lead: "Technical screen needs a list.", rest: "Type up to 80 listings in the toolbar (e.g. PETR4 B3, VALE3 B3, ITUB4 B3) and press Enter." };
      return [{ dataset: "tscr.scan", key: "*", params: { members: figis(list), conds, logic } }];
    },
    toolbar(api) {
      const input = otherInput(api, "List", "PETR4 B3, VALE3 B3", ctx.modifier ?? "", (ids) => ((members = ids), api.reread()), true);
      resolveInitial(api, ctx.modifier, (ids) => (members = ids));
      const c = field("Conditions", conds, "MA200; BRK52; RSI; VOLX or XA:CLOSE:SMA50:5", (v) => ((conds = v.trim() === "" ? TSCR_PRESETS.join(";") : v), api.reread()));
      return toolbarOf(input, c, seg<"AND" | "OR">(["OR", "AND"], logic, (x) => ((logic = x), api.reread()), { OR: "Any", AND: "All" }));
    },
    draw([d], el) {
      if (d === undefined) return null;
      const names = namesOf(list);
      const cs = Array.isArray(d.status["conds"]) ? (d.status["conds"] as Json[]) : [];
      const cols: Col[] = [["key", "Security", "text"], ["signal", "Signal", "int"], ["event", "Event", "text"], ["close", "Close", "num", 2], ...cs.map((c, i): Col => [`c${i}`, jStr(c["id"]) ?? `c${i}`, "int"]), ["flags", "Flags", "text"]];
      const t = grid(cols, d.rows, (id, v) => (id === "key" ? nameOf(names, typeof v === "string" ? v : null) : id === "signal" || /^c\d+$/.test(id) ? (v === 1 ? "✓" : v === 0 ? "·" : DASH) : null));
      const rules = cs.map((c) => `${jStr(c["id"]) ?? ""}: ${jStr(c["rule"]) ?? ""}`).join(" · ");
      return drawnTables(el, [titled("Screen", t), note(rules), ...missingNote(d.status, names)], `${jNum(d.status["matched"]) ?? 0} of ${d.rows.length} match (${logic === "AND" ? "all" : "any"}) · session ${jStr(d.status["session"]) ?? DASH}`, null);
    },
  });
}

// ---- HYPO ---------------------------------------------------------------------------------------------------

export function mountHypo(container: HTMLElement, ctx: WidgetMountContext): Mounted {
  let subject: Listing | null = own(ctx);
  let conds = "rsi:14:<:30";
  let horizons = "1,5,21";
  let window: Window = "10Y";
  let short = false;
  return mountChartPanel(container, ctx, {
    className: "qq qq-hypo",
    noun: "Hypothesis tester",
    needsSecurity: false,
    emptyRest: "Too few stored sessions to test (at least 30).",
    query() {
      if (subject === null) return { lead: "Hypothesis tester needs a security.", rest: "Type the security (e.g. PETR4 B3) and the conditions (e.g. rsi:14:<:30; ret:5:<:-5) in the toolbar." };
      const params = withFrom(window, { conds, horizons, short: short ? "1" : "0" });
      return [
        { dataset: "hypo.horizons", key: subject.figi, params },
        { dataset: "hypo.equity", key: subject.figi, params },
      ];
    },
    toolbar(api) {
      const s = otherInput(api, "Security", "PETR4 B3", ctx.symbolDisplay ?? "", (ids) => ((subject = ids[0] ?? null), api.reread()), false);
      const c = field("If", conds, "rsi:14:<:30; ma:200:above; ret:1:<:-3@<FIGI>", (v) => ((conds = v), api.reread()));
      const h = field("Horizons", horizons, "1,5,21", (v) => ((horizons = v), api.reread()));
      return toolbarOf(s, c, h, seg<"L" | "S">(["L", "S"], short ? "S" : "L", (x) => ((short = x === "S"), api.reread()), { L: "Long", S: "Short" }), seg<Window>(WINDOWS, window, (x) => ((window = x), api.reread())));
    },
    draw([hz, eq], el) {
      if (hz === undefined) return null;
      const st = hz.status;
      const stats = kv([
        { key: "Hypothesis", value: (Array.isArray(st["conds"]) ? (st["conds"] as unknown[]).map(String) : []).join(" AND ") || DASH },
        { key: "Signal days / evaluable", value: `${jNum(st["signals"]) ?? 0} / ${jNum(st["evaluable"]) ?? 0}` },
        { key: "Active on the last day", value: st["active_now"] === true ? "Yes" : st["active_now"] === false ? "No" : DASH },
        { key: "In/out-of-sample split", value: jStr(st["split_date"]) ?? DASH },
        { key: `Trades (${jNum(st["horizon"]) ?? ""}-day hold)`, value: `${jNum(st["trades"]) ?? 0} · win ${shareOf(jNum(st["win_rate"]))}` },
        { key: "Total / buy & hold", value: `${pctOf(jNum(st["total"]))} / ${pctOf(jNum(st["bh_total"]))}` },
        { key: "Max drawdown / B&H", value: `${pctOf(jNum(st["max_dd"]))} / ${pctOf(jNum(st["bh_max_dd"]))}` },
      ]);
      const t = grid(
        [
          ["h", "h", "int"],
          ["n", "Events", "int"],
          ["mean", "Mean %", "num", 2],
          ["hit", "Hit", "pct"],
          ["u_mean", "Others %", "num", 2],
          ["excess", "Excess %", "num", 2],
          ["welch_p", "Welch p", "p"],
          ["boot_p", "Boot p", "p"],
          ["d", "Cohen d", "num", 2],
          ["is_mean", "IS mean %", "num", 2],
          ["oos_mean", "OOS mean %", "num", 2],
          ["oos_welch_p", "OOS p", "p"],
        ],
        hz.rows,
      );
      const caveats = (Array.isArray(st["caveats"]) ? (st["caveats"] as unknown[]) : []).map((c) => note(`⚠ ${String(c)}`));
      const series = [
        { spec: { id: "eq", title: "Signal strategy", token: "accent" as const, width: 2 as const, pane: 0 }, points: line(eq?.rows ?? [], "equity") },
        { spec: { id: "hold", title: "Buy & hold", token: "series-2" as const, pane: 0 }, points: line(eq?.rows ?? [], "hold") },
      ];
      const extra = [stats.el, block("Forward returns after the signal", t.el), ...caveats, note("Event study: forward returns of the signal days against every other evaluable day (one-sample and Welch t, bootstrap p, Bonferroni across horizons). Past behaviour, not a forecast."), rawNote(st)];
      const drawn = chartDrawn(el, series, extra, `${subject?.display ?? ""} · ${jStr(st["last_date"]) ?? DASH}`, lastDateMs(eq?.rows ?? []));
      return { ...drawn, teardown: () => (drawn.teardown(), stats.destroy(), t.destroy()) };
    },
  });
}

// ---- OBT ----------------------------------------------------------------------------------------------------

type Strat = "CC" | "PP" | "SP" | "STRADDLE";
const STRAT_LABELS = { CC: "Covered call", PP: "Protective put", SP: "Short put", STRADDLE: "Long straddle" };

export function mountObt(container: HTMLElement, ctx: WidgetMountContext): Mounted {
  let strategy: Strat = "CC";
  let otm = "5";
  let rate = "0";
  let years: Years = "5";
  return mountChartPanel(container, ctx, {
    className: "qq qq-obt",
    noun: "Option back-test",
    needsSecurity: true,
    emptyRest: "Too few stored sessions after the volatility window.",
    query(figi) {
      const params = { strategy, otm, rate, years };
      return [
        { dataset: "obt.nav", key: figi, params },
        { dataset: "obt.rolls", key: figi, params },
      ];
    },
    toolbar(api) {
      const r = field("Cash rate %", rate, "0", (v) => ((rate = v.trim() === "" ? "0" : v.trim()), api.reread()));
      return toolbarOf(
        seg<Strat>(["CC", "PP", "SP", "STRADDLE"], strategy, (x) => ((strategy = x), api.reread()), STRAT_LABELS),
        seg<string>(["0", "2", "5", "10"], otm, (x) => ((otm = x), api.reread()), { "0": "ATM", "2": "2% OTM", "5": "5% OTM", "10": "10% OTM" }),
        r,
        seg<Years>(YEARS, years, (x) => ((years = x), api.reread()), YEARS_LABELS),
      );
    },
    draw([n, r], el) {
      if (n === undefined) return null;
      const st = n.status;
      const s = (typeof st["stats"] === "object" && st["stats"] !== null ? st["stats"] : {}) as Record<string, Json>;
      const row = (label: string, x: Json | undefined): KeyValueRow => ({ key: label, value: `${pctOf(jNum(x?.["total"]))} · CAGR ${pctOf(jNum(x?.["cagr"]))} · vol ${shareOf(jNum(x?.["vol"]))} · DD ${pctOf(jNum(x?.["max_dd"]))}` });
      const stats = kv([
        row(STRAT_LABELS[strategy], s["strategy"]),
        row("Stock only", s["hold"]),
        row("Cash", s["cash"]),
        { key: "Rolls / in the money", value: `${jNum(st["rolls"]) ?? 0} / ${shareOf(jNum(st["itm_share"]))}` },
        { key: "Avg premium / roll", value: `${pctOf(jNum(st["avg_prem_pct"]), 2)} / ${pctOf(jNum(st["avg_roll"]), 2)}` },
        { key: "Avg model σ", value: shareOf(jNum(st["avg_sigma"])) },
      ]);
      const rolls = grid(
        [
          ["start", "Open", "text"],
          ["expiry", "Expiry", "text"],
          ["spot", "Spot", "num", 2],
          ["strike", "Strike", "num", 2],
          ["sigma", "σ", "pct"],
          ["prem_pct", "Premium", "signedPct"],
          ["und_ret", "Stock", "signedPct"],
          ["ret", "Strategy", "signedPct"],
          ["itm", "ITM", "int"],
        ],
        (r?.rows ?? []).slice(0, 60),
      );
      const series = [
        { spec: { id: "nav", title: STRAT_LABELS[strategy], token: "accent" as const, width: 2 as const, pane: 0 }, points: line(n.rows, "nav") },
        { spec: { id: "hold", title: "Stock", token: "series-2" as const, pane: 0 }, points: line(n.rows, "hold") },
        { spec: { id: "cash", title: "Cash", token: "series-3" as const, pane: 0 }, points: line(n.rows, "cash") },
      ];
      const extra = [stats.el, block("Rolls (newest first)", rolls.el), note("Model mode: European Black–Scholes on trailing realised volatility, monthly third-Friday expiries, settlement at intrinsic value; no dividends; the cash leg earns the typed constant rate. Historical B3 chains are not used."), rawNote(st)];
      const drawn = chartDrawn(el, series, extra, `${STRAT_LABELS[strategy]} · ${otm === "0" ? "ATM" : `${otm}% OTM`} · to ${lastDate(n.rows)}`, lastDateMs(n.rows));
      return { ...drawn, teardown: () => (drawn.teardown(), stats.destroy(), rolls.destroy()) };
    },
  });
}

// ---- BENCH --------------------------------------------------------------------------------------------------

type Sig = "MOM" | "MOM6" | "REV" | "LOWVOL";

export function mountBench(container: HTMLElement, ctx: WidgetMountContext): Mounted {
  let members: Listing[] = [];
  let q = "5";
  let signal: Sig = "MOM";
  let list: Listing[] = [];
  return mountChartPanel(container, ctx, {
    className: "qq qq-bench",
    noun: "Factor bench",
    needsSecurity: false,
    emptyRest: "Too few months with enough eligible names.",
    query(figi) {
      list = withSecurity(ctx, figi, members).slice(0, 80);
      if (list.length < 5) return { lead: "Factor bench needs a list of at least 5 names.", rest: "Type the universe in the toolbar (e.g. PETR4 B3, VALE3 B3, ITUB4 B3, BBDC4 B3, ABEV3 B3, …)." };
      const params = { members: figis(list), q, signal };
      return [
        { dataset: "bench.signals", key: "*", params },
        { dataset: "bench.months", key: "*", params },
      ];
    },
    toolbar(api) {
      const input = otherInput(api, "Universe", "PETR4 B3, VALE3 B3, …", ctx.modifier ?? "", (ids) => ((members = ids), api.reread()), true);
      resolveInitial(api, ctx.modifier, (ids) => (members = ids));
      return toolbarOf(input, seg<string>(["3", "5", "10"], q, (x) => ((q = x), api.reread()), { "3": "Terciles", "5": "Quintiles", "10": "Deciles" }), seg<Sig>(["MOM", "MOM6", "REV", "LOWVOL"], signal, (x) => ((signal = x), api.reread())));
    },
    draw([s, m], el) {
      if (s === undefined) return null;
      const names = namesOf(list);
      const st = s.status;
      const t = grid(
        [
          ["signal", "Signal", "text"],
          ["months", "Months", "int"],
          ["ic", "IC", "num", 3],
          ["t", "t", "num", 2],
          ["hit", "IC > 0", "pct"],
          ["ic1", "IC 1m", "num", 3],
          ["ic3", "IC 3m", "num", 3],
          ["ic12", "IC 12m", "num", 3],
          ["monotonicity", "Monotonic", "num", 2],
          ["turnover", "Turnover", "pct"],
          ["ls_ann", "L/S ann.", "signedPct"],
          ["net_ann", "Net ann.", "signedPct"],
          ["sharpe", "Sharpe", "num", 2],
          ["dsr", "DSR", "num", 2],
        ],
        s.rows,
      );
      const of = kv([
        { key: "Universe / months", value: `${list.length} / ${jNum(st["months"]) ?? 0}` },
        { key: "Sharpe to beat (ann.)", value: fx(jNum(st["sr0_ann"]), 2) },
        { key: "Prob. of backtest overfitting", value: shareOf(jNum(st["pbo"])) },
        { key: "Prob. out-of-sample loss", value: shareOf(jNum(st["prob_oos_loss"])) },
        { key: "Note", value: jStr(st["overfit_note"]) ?? DASH },
      ]);
      const series = [
        { spec: { id: "gross", title: `${signal} long–short (gross)`, token: "accent" as const, width: 2 as const, pane: 0 }, points: line(m?.rows ?? [], "gross_lvl") },
        { spec: { id: "net", title: "Net of costs", token: "series-2" as const, pane: 0 }, points: line(m?.rows ?? [], "net_lvl") },
        { spec: { id: "ic", title: "Monthly IC", token: "series-3" as const, pane: 1, kind: "histogram" as const }, points: line(m?.rows ?? [], "ic") },
      ];
      const extra = [block("Signals", t.el), of.el, ...missingNote(st, names), note("Price-only signals over the stored closes of the typed universe (month ends; a name needs 150 sessions in the trailing year). Size, value, earnings-yield and quality need a point-in-time fundamentals panel and are not computed."), rawNote(st)];
      const drawn = chartDrawn(el, series, extra, `${list.length} names · ${q}-tiles · ${signal}`, lastDateMs(m?.rows ?? []));
      return { ...drawn, teardown: () => (drawn.teardown(), t.destroy(), of.destroy()) };
    },
  });
}

// ---- FCTR ---------------------------------------------------------------------------------------------------

export function mountFctr(container: HTMLElement, ctx: WidgetMountContext): Mounted {
  let members: Listing[] = [];
  let bench: Listing | null = null;
  let target: Listing | null = own(ctx);
  let list: Listing[] = [];
  return mountChartPanel(container, ctx, {
    className: "qq qq-fctr",
    noun: "Factors",
    needsSecurity: false,
    emptyRest: "Too few months with enough eligible names.",
    query() {
      list = members.slice(0, 80);
      if (list.length < 5 || bench === null) return { lead: "Factors need a benchmark and a universe of at least 5 names.", rest: "Type the benchmark (e.g. BOVA11 B3) and the universe (e.g. PETR4 B3, VALE3 B3, ITUB4 B3, …); a security shows its loadings." };
      const params = { members: figis(list), bench: bench.figi };
      const qs = [
        { dataset: "fctr.factors", key: "*", params },
        { dataset: "fctr.stats", key: "*", params },
      ];
      return target === null ? qs : [...qs, { dataset: "fctr.loadings", key: target.figi, params }, { dataset: "fctr.rolling", key: target.figi, params }];
    },
    toolbar(api) {
      const b = otherInput(api, "Bench", "BOVA11 B3", "", (ids) => ((bench = ids[0] ?? null), api.reread()), false);
      const u = otherInput(api, "Universe", "PETR4 B3, VALE3 B3, …", ctx.modifier ?? "", (ids) => ((members = ids), api.reread()), true);
      const t = otherInput(api, "Loadings of", "PETR4 B3", ctx.symbolDisplay ?? "", (ids) => ((target = ids[0] ?? null), api.reread()), false);
      resolveInitial(api, ctx.modifier, (ids) => (members = ids));
      return toolbarOf(b, u, t);
    },
    draw([f, s, l, r], el) {
      if (f === undefined) return null;
      const names = namesOf(list);
      const stats = grid(
        [
          ["factor", "Factor", "text"],
          ["n", "Months", "int"],
          ["ann_mean", "Mean ann.", "signedPct"],
          ["vol", "Vol", "pct"],
          ["sharpe", "Sharpe", "num", 2],
          ["t", "t", "num", 2],
          ["cum", "Cumulative", "signedPct"],
          ["max_dd", "Max DD", "signedPct"],
          ["hit", "Hit", "pct"],
        ],
        s?.rows ?? [],
      );
      const parts: (Owned | HTMLElement)[] = [titled("Factor statistics (monthly)", stats)];
      if (l !== undefined) {
        const lt = grid(
          [
            ["factor", "Factor", "text"],
            ["coef", "Loading", "num", 3],
            ["t", "t", "num", 2],
            ["p", "p", "p"],
          ],
          l.rows,
        );
        const ls = l.status;
        parts.push(
          titled(`Loadings of ${target?.display ?? ""}`, lt),
          kv([
            { key: "α ann.", value: `${pctOf(jNum(ls["alpha_ann"]))} (t ${fx(jNum(ls["alpha_t"]), 2)})` },
            { key: "R² / adj.", value: `${fx(jNum(ls["r2"]))} / ${fx(jNum(ls["adj_r2"]))}` },
            { key: "Residual vol", value: shareOf(jNum(ls["resid_vol"])) },
            { key: "Months", value: String(jNum(ls["n"]) ?? 0) },
          ]),
        );
      }
      parts.push(...missingNote(f.status, names), note("MKT is the benchmark's monthly return (risk-free rate taken as 0); WML and LOWVOL are long–short 30 % portfolios of the typed universe by 12–1 momentum and trailing-year volatility. SMB and HML need point-in-time fundamentals and are not built."), rawNote(f.status));
      const series = [
        { spec: { id: "mkt", title: "MKT", token: "accent" as const, pane: 0, kind: "histogram" as const }, points: line(f.rows, "MKT") },
        { spec: { id: "wml", title: "WML", token: "series-2" as const, pane: 1, kind: "histogram" as const }, points: line(f.rows, "WML") },
        { spec: { id: "lowvol", title: "LOWVOL", token: "series-3" as const, pane: 2, kind: "histogram" as const }, points: line(f.rows, "LOWVOL") },
        ...(r === undefined ? [] : ["MKT", "WML", "LOWVOL"].map((c, i) => ({ spec: { id: `b${c}`, title: `β ${c} (36m)`, pane: 3, ...(i === 0 ? { token: "series-4" as const } : {}) }, points: line(r.rows, c) }))),
      ];
      const holder = document.createElement("div");
      const drawn = drawnTables(holder, parts, "", null);
      const chart = chartDrawn(el, series, [holder], `${list.length} names vs ${bench?.display ?? DASH} · ${f.rows.length} months`, lastDateMs(f.rows), { className: "cj-chart--tall" });
      return { ...chart, teardown: () => (chart.teardown(), drawn.teardown()) };
    },
  });
}

export type { Decoded };
