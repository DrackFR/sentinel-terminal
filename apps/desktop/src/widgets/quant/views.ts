// Quant I statistics panels (PersonalBB parity batch P): CORR, CORM, REG, SDIAG, VOLS, DRAW, ANOM, EVTS and
// FCST. Every number comes from the host's `sentinel_core::quant` kernels over the stored raw daily bars
// (`fetch_dataset_arrow`, as of now); the panel only lays out tables, charts and statements (S4).
import type { WidgetMountContext } from "../../registry/contracts";
import { DataTable, type Column } from "../../ui/DataTable";
import { DASH, fmtNumber, fmtSigned, toneOf } from "../../ui/format";
import { KeyValue, type KeyValueRow } from "../../ui/KeyValue";
import { block } from "../equities/shared";
import { histogramSvg } from "../charts/chart";
import { bins, jNum, jStr, line, type Decoded, type Json } from "../charts/data";
import { field, mountChartPanel, type Drawn, type Mounted, type PanelApi, type Query } from "../charts/frame";
import { chartDrawn, lastDate, lastDateMs, note, otherInput, pctOf, rawNote, seg, shareOf, span, toolbarOf, withFrom, WINDOWS, type Window } from "../charts/views";
import { num, str, type Row } from "../monitors/data/arrow";

export type Listing = { figi: string; display: string };

const fx = (v: number | null, dp = 3): string => (v === null ? DASH : fmtNumber(v, { dp }));
const pval = (v: number | null): string => (v === null ? DASH : v < 0.0001 ? "<0.0001" : fmtNumber(v, { dp: 4 }));
const nameOf = (names: ReadonlyMap<string, string>, k: string | null): string => (k === null ? DASH : names.get(k) ?? k);
const endMs = (st: Json): number | null => {
  const e = jStr(st["end"]);
  return e === null ? null : Date.parse(`${e}T23:59:59Z`);
};
function kv(rows: KeyValueRow[]): ReturnType<typeof KeyValue> {
  return KeyValue({ dense: true, groups: [{ rows }] });
}
function table(columns: Column<Row>[], rows: readonly Row[], key: (r: Row, i: number) => string): ReturnType<typeof DataTable<Row>> {
  const indexed = rows.map((r, i) => ({ ...r, __i: i }) as Row);
  return DataTable<Row>({ columns, rows: indexed, rowKey: (r) => key(r, num(r["__i"]) ?? 0), size: "xs" });
}
/** An SVG inside a div, for `block`. */
function boxed(svg: SVGSVGElement): HTMLElement {
  const d = document.createElement("div");
  d.className = "qp-svg";
  d.append(svg);
  return d;
}
function missingNote(st: Json, names: ReadonlyMap<string, string>): HTMLElement | null {
  const m = Array.isArray(st["missing"]) ? (st["missing"] as unknown[]).map((x) => nameOf(names, String(x))) : [];
  return m.length === 0 ? null : note(`Not synced yet: ${m.join(", ")}. They appear after their first sync.`);
}

/** The heat step (−3..3) of a correlation, for the `--heat-*` token classes. */
export function heatStep(v: number | null): number {
  if (v === null) return 0;
  const s = Math.round(v * 3.5);
  return Math.max(-3, Math.min(3, s));
}

/** The correlation matrix as a heat table (cells in the host's display order). */
export function heatTable(rows: readonly Row[], names: ReadonlyMap<string, string>): HTMLElement {
  const n = Math.round(Math.sqrt(rows.length));
  const keys: string[] = [];
  for (const r of rows) if (num(r["row"]) === 0) keys[num(r["col"]) ?? 0] = str(r["col_key"]) ?? "";
  const t = document.createElement("table");
  t.className = "qp-heat";
  const head = document.createElement("tr");
  head.append(document.createElement("th"));
  for (const k of keys) {
    const th = document.createElement("th");
    th.textContent = nameOf(names, k);
    head.append(th);
  }
  t.append(head);
  for (let i = 0; i < n; i++) {
    const tr = document.createElement("tr");
    const th = document.createElement("th");
    th.textContent = nameOf(names, keys[i] ?? null);
    tr.append(th);
    for (let j = 0; j < n; j++) {
      const cell = rows.find((r) => num(r["row"]) === i && num(r["col"]) === j);
      const v = cell === undefined ? null : num(cell["corr"]);
      const td = document.createElement("td");
      const step = heatStep(v);
      td.className = `qp-heat__cell qp-heat--${step < 0 ? `n${-step}` : step > 0 ? `p${step}` : "0"}`;
      td.textContent = v === null ? DASH : fmtNumber(v, { dp: 2 });
      td.title = `${nameOf(names, keys[i] ?? null)} × ${nameOf(names, keys[j] ?? null)}: ${num(cell?.["obs"]) ?? 0} obs`;
      tr.append(td);
    }
    t.append(tr);
  }
  return t;
}

/** A scatter of two return columns with the host's fitted line (α + β·x). */
export function scatterSvg(rows: readonly Row[], xCol: string, yCol: string, alpha: number | null, beta: number | null): SVGSVGElement {
  const NS = "http://www.w3.org/2000/svg";
  const W = 320;
  const H = 240;
  const P = 24;
  const svg = document.createElementNS(NS, "svg");
  svg.setAttribute("viewBox", `0 0 ${W} ${H}`);
  svg.setAttribute("class", "qp-scatter");
  const pts = rows.flatMap((r) => {
    const x = num(r[xCol]);
    const y = num(r[yCol]);
    return x === null || y === null ? [] : [{ x, y }];
  });
  if (pts.length === 0) return svg;
  const lim = (vs: number[]): [number, number] => {
    const lo = Math.min(...vs);
    const hi = Math.max(...vs);
    return hi > lo ? [lo, hi] : [lo - 1, hi + 1];
  };
  const [x0, x1] = lim(pts.map((p) => p.x));
  const [y0, y1] = lim(pts.map((p) => p.y));
  const sx = (v: number): number => P + ((v - x0) / (x1 - x0)) * (W - 2 * P);
  const sy = (v: number): number => H - P - ((v - y0) / (y1 - y0)) * (H - 2 * P);
  for (const p of pts) {
    const c = document.createElementNS(NS, "circle");
    c.setAttribute("cx", sx(p.x).toFixed(1));
    c.setAttribute("cy", sy(p.y).toFixed(1));
    c.setAttribute("r", "1.6");
    c.setAttribute("class", "qp-scatter__pt");
    svg.append(c);
  }
  if (alpha !== null && beta !== null) {
    const l = document.createElementNS(NS, "line");
    l.setAttribute("x1", sx(x0).toFixed(1));
    l.setAttribute("y1", sy(alpha + beta * x0).toFixed(1));
    l.setAttribute("x2", sx(x1).toFixed(1));
    l.setAttribute("y2", sy(alpha + beta * x1).toFixed(1));
    l.setAttribute("class", "qp-scatter__fit");
    svg.append(l);
  }
  return svg;
}

/** A small line chart over integer x (the event-study path), with an optional band. */
export function pathSvg(rows: readonly Row[], x: string, y: string, lo: string, hi: string): SVGSVGElement {
  const NS = "http://www.w3.org/2000/svg";
  const W = 640;
  const H = 220;
  const P = 28;
  const svg = document.createElementNS(NS, "svg");
  svg.setAttribute("viewBox", `0 0 ${W} ${H}`);
  svg.setAttribute("class", "qp-path");
  svg.setAttribute("preserveAspectRatio", "none");
  const pts = rows.flatMap((r) => {
    const a = num(r[x]);
    const b = num(r[y]);
    return a === null || b === null ? [] : [{ x: a, y: b, lo: num(r[lo]), hi: num(r[hi]) }];
  });
  if (pts.length < 2) return svg;
  const xs = pts.map((p) => p.x);
  const ys = pts.flatMap((p) => [p.y, p.lo ?? p.y, p.hi ?? p.y, 0]);
  const [x0, x1] = [Math.min(...xs), Math.max(...xs)];
  const [y0, y1] = [Math.min(...ys), Math.max(...ys)];
  const sx = (v: number): number => P + ((v - x0) / (x1 - x0 || 1)) * (W - 2 * P);
  const sy = (v: number): number => H - P - ((v - y0) / (y1 - y0 || 1)) * (H - 2 * P);
  const band = pts.filter((p) => p.lo !== null && p.hi !== null);
  if (band.length > 1) {
    const poly = document.createElementNS(NS, "path");
    const top = band.map((p, i) => `${i === 0 ? "M" : "L"}${sx(p.x).toFixed(1)},${sy(p.hi ?? 0).toFixed(1)}`).join(" ");
    const bot = [...band].reverse().map((p) => `L${sx(p.x).toFixed(1)},${sy(p.lo ?? 0).toFixed(1)}`).join(" ");
    poly.setAttribute("d", `${top} ${bot} Z`);
    poly.setAttribute("class", "qp-path__band");
    svg.append(poly);
  }
  const zero = document.createElementNS(NS, "line");
  zero.setAttribute("x1", String(P));
  zero.setAttribute("x2", String(W - P));
  zero.setAttribute("y1", sy(0).toFixed(1));
  zero.setAttribute("y2", sy(0).toFixed(1));
  zero.setAttribute("class", "qp-path__zero");
  svg.append(zero);
  if (x0 <= 0 && x1 >= 0) {
    const d0 = document.createElementNS(NS, "line");
    d0.setAttribute("x1", sx(0).toFixed(1));
    d0.setAttribute("x2", sx(0).toFixed(1));
    d0.setAttribute("y1", String(P));
    d0.setAttribute("y2", String(H - P));
    d0.setAttribute("class", "qp-path__zero");
    svg.append(d0);
  }
  const path = document.createElementNS(NS, "path");
  path.setAttribute("d", pts.map((p, i) => `${i === 0 ? "M" : "L"}${sx(p.x).toFixed(1)},${sy(p.y).toFixed(1)}`).join(" "));
  path.setAttribute("class", "qp-path__line");
  svg.append(path);
  for (const v of [x0, 0, x1]) {
    const t = document.createElementNS(NS, "text");
    t.setAttribute("x", sx(v).toFixed(1));
    t.setAttribute("y", String(H - 8));
    t.setAttribute("text-anchor", "middle");
    t.setAttribute("class", "qp-path__axis");
    t.textContent = String(v);
    svg.append(t);
  }
  return svg;
}

/** Resolves the typed modifier at mount (as GR does) so `CORR VALE3 B3` reads at once. */
function resolveInitial(api: PanelApi, text: string | undefined, set: (ids: Listing[]) => void): void {
  const parts = (text ?? "").split(",").map((t) => t.trim()).filter((t) => t !== "");
  if (parts.length === 0) return;
  void Promise.all(parts.map((t) => api.addListing(t))).then((res) => {
    if (!api.alive()) return;
    set(res.filter((r): r is Listing => "figi" in r));
    api.reread();
  });
}

/** The panel's security followed by the typed listings. */
function withSecurity(ctx: WidgetMountContext, figi: string, others: readonly Listing[]): Listing[] {
  const own = figi === "" ? [] : [{ figi, display: ctx.symbolDisplay ?? figi }];
  return [...own, ...others.filter((o) => o.figi !== figi)];
}
const namesOf = (list: readonly Listing[]): Map<string, string> => new Map(list.map((l) => [l.figi, l.display]));

type Freq = "D" | "W" | "M";
const FREQ_LABELS = { D: "Daily", W: "Weekly", M: "Monthly" };

// ---- CORR ---------------------------------------------------------------------------------------------------

export function mountCorr(container: HTMLElement, ctx: WidgetMountContext): Mounted {
  let others: Listing[] = [];
  let freq: Freq = "D";
  let window: Window = "3Y";
  let list: Listing[] = [];
  return mountChartPanel(container, ctx, {
    className: "qp qp-corr",
    noun: "Correlation",
    needsSecurity: false,
    emptyRest: "The listings share no stored session in this window.",
    query(figi) {
      list = withSecurity(ctx, figi, others);
      if (list.length < 2) return { lead: "Correlation needs two listings.", rest: "Type the other listing in the toolbar (e.g. VALE3 B3); three or more show the matrix." };
      const [a, b] = list;
      if (list.length === 2 && a !== undefined && b !== undefined) return [{ dataset: "corr.pair", key: a.figi, params: withFrom(window, { other: b.figi, freq }) }];
      return [{ dataset: "corr.matrix", key: "*", params: withFrom(window, { members: list.slice(0, 20).map((l) => l.figi).join(","), freq }) }];
    },
    toolbar(api) {
      const input = otherInput(api, "vs", "VALE3 B3, ITUB4 B3", ctx.modifier ?? "", (ids) => ((others = ids.slice(0, 20)), api.reread()), true);
      resolveInitial(api, ctx.modifier, (ids) => (others = ids.slice(0, 20)));
      return toolbarOf(input, seg<Freq>(["D", "W", "M"], freq, (x) => ((freq = x), api.reread()), FREQ_LABELS), seg<Window>(WINDOWS, window, (x) => ((window = x), api.reread())));
    },
    draw([d], el) {
      if (d === undefined) return null;
      const names = namesOf(list);
      if ("row_key" in (d.rows[0] ?? {})) {
        const extra = [missingNote(d.status, names)].filter((x): x is HTMLElement => x !== null);
        el.append(block("Correlation of returns", heatTable(d.rows, names)), note("Pearson correlation of simple returns on the dates each pair shares (closes sampled at the chosen frequency)."), ...extra, rawNote(d.status));
        return { teardown: () => undefined, detail: `${list.length} listings · ${FREQ_LABELS[freq]}`, knownAtMs: null };
      }
      const st = d.status;
      const a = list[0]?.display ?? "A";
      const b = list[1]?.display ?? "B";
      const stats = kv([
        { key: "ρ (log returns)", value: fx(jNum(st["corr"])), tone: toneOf(jNum(st["corr"])) },
        { key: "95% CI", value: `${fx(jNum(st["ci_lo"]), 2)} … ${fx(jNum(st["ci_hi"]), 2)}` },
        { key: `β (${a} on ${b})`, value: fx(jNum(st["beta"])) },
        { key: "α per period", value: pctOf(jNum(st["alpha"]), 3) },
        { key: "R²", value: fx(jNum(st["r2"])) },
        { key: "t (β)", value: fx(jNum(st["t_beta"]), 2) },
        { key: "p (β)", value: pval(jNum(st["p_beta"])) },
        { key: "ρ of levels", value: fx(jNum(st["level_corr"]), 2) },
        { key: `Vol ${a} / ${b}`, value: `${shareOf(jNum(st["vol_a"]))} / ${shareOf(jNum(st["vol_b"]))}` },
        { key: "Relative", value: pctOf(jNum(st["relative"])), tone: toneOf(jNum(st["relative"])) },
        { key: "Observations", value: String(jNum(st["n"]) ?? 0) },
      ]);
      const series = [
        { spec: { id: "a", title: `${a} (=100)`, token: "accent" as const, width: 2 as const, pane: 0 }, points: line(d.rows, "a_rebased") },
        { spec: { id: "b", title: `${b} (=100)`, token: "series-2" as const, pane: 0 }, points: line(d.rows, "b_rebased") },
        { spec: { id: "roll", title: `Rolling ρ (${jNum(st["window"]) ?? ""})`, token: "series-3" as const, pane: 1 }, points: line(d.rows, "rolling") },
      ];
      const scatter = block(`Return scatter · ${b} (x) × ${a} (y)`, boxed(scatterSvg(d.rows, "ret_b", "ret_a", jNum(st["alpha"]), jNum(st["beta"]))));
      const extra = [stats.el, scatter, note("Correlation and β of log returns on common sessions; the correlation of levels is shown for reference only (trending series correlate by construction)."), rawNote(st)];
      const drawn = chartDrawn(el, series, extra, `${a} × ${b} · ${FREQ_LABELS[freq]} · to ${lastDate(d.rows)}`, lastDateMs(d.rows), { className: "cj-chart--tall" });
      return { ...drawn, teardown: () => (drawn.teardown(), stats.destroy()) };
    },
  });
}

// ---- CORM ---------------------------------------------------------------------------------------------------

type LinkageId = "average" | "single" | "complete";

export function mountCorm(container: HTMLElement, ctx: WidgetMountContext): Mounted {
  let members: Listing[] = [];
  let freq: Freq = "D";
  let window: Window = "1Y";
  let linkage: LinkageId = "average";
  let list: Listing[] = [];
  return mountChartPanel(container, ctx, {
    className: "qp qp-corm",
    noun: "Correlation matrix",
    needsSecurity: false,
    emptyRest: "The listings share no stored session in this window.",
    query(figi) {
      list = withSecurity(ctx, figi, members).slice(0, 40);
      if (list.length < 2) return { lead: "Correlation matrix needs a list.", rest: "Type up to 40 listings in the toolbar (e.g. PETR4 B3, VALE3 B3, ITUB4 B3) and press Enter." };
      return [{ dataset: "corm.matrix", key: "*", params: withFrom(window, { members: list.map((l) => l.figi).join(","), freq, linkage }) }];
    },
    toolbar(api) {
      const input = otherInput(api, "List", "PETR4 B3, VALE3 B3, ITUB4 B3", ctx.modifier ?? "", (ids) => ((members = ids), api.reread()), true);
      resolveInitial(api, ctx.modifier, (ids) => (members = ids));
      return toolbarOf(
        input,
        seg<LinkageId>(["average", "single", "complete"], linkage, (x) => ((linkage = x), api.reread()), { average: "Average", single: "Single", complete: "Complete" }),
        seg<Freq>(["D", "W", "M"], freq, (x) => ((freq = x), api.reread()), FREQ_LABELS),
        seg<Window>(WINDOWS, window, (x) => ((window = x), api.reread())),
      );
    },
    draw([d], el) {
      if (d === undefined) return null;
      const names = namesOf(list);
      const merges = Array.isArray(d.status["merges"]) ? (d.status["merges"] as Json[]) : [];
      const leaves = Array.isArray(d.status["leaves"]) ? (d.status["leaves"] as unknown[]).map(String) : [];
      const label = (id: number): string => (id < leaves.length ? nameOf(names, leaves[id] ?? null) : `#${id - leaves.length + 1}`);
      const mt = table(
        [
          { id: "k", header: "#", width: "32px", value: (r) => (num(r["__i"]) ?? 0) + 1 },
          { id: "l", header: "Joins", value: (r) => `${label(num(r["left"]) ?? 0)} + ${label(num(r["right"]) ?? 0)}` },
          { id: "h", header: "Distance", align: "right", value: (r) => num(r["height"]), render: (r) => span(fx(num(r["height"]))) },
          { id: "s", header: "Size", align: "right", value: (r) => num(r["size"]) },
        ],
        merges as Row[],
        (_, i) => String(i),
      );
      const extra = [missingNote(d.status, names)].filter((x): x is HTMLElement => x !== null);
      el.append(
        block("Clustered correlation of returns", heatTable(d.rows, names)),
        note("Rows and columns follow a hierarchical clustering on the distance √(½(1 − ρ)); blocks of strong colour move together. The merges below build the dendrogram, nearest first."),
        block("Merges", mt.el),
        ...extra,
        rawNote(d.status),
      );
      return { teardown: () => mt.destroy(), detail: `${list.length} listings · ${linkage} linkage · ${FREQ_LABELS[freq]}`, knownAtMs: null };
    },
  });
}

// ---- REG ----------------------------------------------------------------------------------------------------

type Tr = "RET" | "PCT" | "DIFF" | "LEVEL";
type Cov = "classic" | "HC1" | "HC3" | "HAC";
type RegView = "fit" | "rolling";

export function mountReg(container: HTMLElement, ctx: WidgetMountContext): Mounted {
  let y: Listing | null = ctx.canonicalFigi === undefined ? null : { figi: ctx.canonicalFigi, display: ctx.symbolDisplay ?? ctx.canonicalFigi };
  let xs: Listing[] = [];
  let tr: Tr = "RET";
  let freq: Freq = "D";
  let cov: Cov = "classic";
  let window: Window = "3Y";
  let view: RegView = "fit";
  return mountChartPanel(container, ctx, {
    className: "qp qp-reg",
    noun: "Regression",
    needsSecurity: false,
    emptyRest: "The series share no stored session in this window.",
    query() {
      if (y === null || xs.length === 0) return { lead: "Regression needs y and at least one regressor.", rest: "Type y (e.g. PETR4 B3) and the regressors (e.g. VALE3 B3, ITUB4 B3) in the toolbar." };
      const params = withFrom(window, { x: xs.map((l) => l.figi).join(","), transform: tr, freq, cov });
      return [
        { dataset: "reg.coefs", key: y.figi, params },
        view === "fit" ? { dataset: "reg.fit", key: y.figi, params } : { dataset: "reg.rolling", key: y.figi, params: { ...params, roll: freq === "D" ? "126" : freq === "W" ? "52" : "24" } },
      ];
    },
    toolbar(api) {
      const yIn = otherInput(api, "y", "PETR4 B3", ctx.symbolDisplay ?? "", (ids) => ((y = ids[0] ?? null), api.reread()), false);
      const xIn = otherInput(api, "on", "VALE3 B3, ITUB4 B3", ctx.modifier ?? "", (ids) => ((xs = ids.slice(0, 8)), api.reread()), true);
      resolveInitial(api, ctx.modifier, (ids) => (xs = ids.slice(0, 8)));
      return toolbarOf(
        yIn,
        xIn,
        seg<Tr>(["RET", "PCT", "DIFF", "LEVEL"], tr, (x) => ((tr = x), api.reread()), { RET: "Log ret", PCT: "% ret", DIFF: "Diff", LEVEL: "Level" }),
        seg<Freq>(["D", "W", "M"], freq, (x) => ((freq = x), api.reread()), FREQ_LABELS),
        seg<Cov>(["classic", "HC1", "HC3", "HAC"], cov, (x) => ((cov = x), api.reread()), { classic: "OLS SE", HC1: "HC1", HC3: "HC3", HAC: "HAC" }),
        seg<Window>(WINDOWS, window, (x) => ((window = x), api.reread())),
        seg<RegView>(["fit", "rolling"], view, (x) => ((view = x), api.reread()), { fit: "Fit", rolling: "Rolling β" }),
      );
    },
    draw([c, f], el) {
      if (c === undefined) return null;
      const st = c.status;
      const names = namesOf([...(y === null ? [] : [y]), ...xs]);
      const coefs = table(
        [
          { id: "name", header: "Term", value: (r) => (str(r["name"]) === "const" ? "Constant" : nameOf(names, str(r["name"]))) },
          { id: "coef", header: "Coef", align: "right", value: (r) => num(r["coef"]), render: (r) => span(fx(num(r["coef"]), 4)) },
          { id: "se", header: "SE", align: "right", value: (r) => num(r["se"]), render: (r) => span(fx(num(r["se"]), 4)) },
          { id: "t", header: "t", align: "right", value: (r) => num(r["t"]), render: (r) => span(fx(num(r["t"]), 2)) },
          { id: "p", header: "p", align: "right", value: (r) => num(r["p"]), render: (r) => span(pval(num(r["p"]))), tone: (r) => ((num(r["p"]) ?? 1) < 0.05 ? "accent" : "neutral") },
          { id: "ci", header: "95% CI", align: "right", value: (r) => `${fx(num(r["lo"]), 4)} … ${fx(num(r["hi"]), 4)}` },
          { id: "vif", header: "VIF", align: "right", value: (r) => num(r["vif"]), render: (r) => span(fx(num(r["vif"]), 2)) },
        ],
        c.rows,
        (r) => str(r["name"]) ?? "",
      );
      const test = (v: unknown, p: unknown): string => `${fx(jNum(v), 2)} (p ${pval(jNum(p))})`;
      const fit = kv([
        { key: "n / df", value: `${jNum(st["n"]) ?? 0} / ${jNum(st["df"]) ?? 0}` },
        { key: "R² / adj.", value: `${fx(jNum(st["r2"]))} / ${fx(jNum(st["adj_r2"]))}` },
        { key: "F", value: test(st["f"], st["f_p"]) },
        { key: "AIC / BIC", value: `${fx(jNum(st["aic"]), 1)} / ${fx(jNum(st["bic"]), 1)}` },
        { key: "Durbin–Watson", value: fx(jNum(st["dw"]), 2) },
        { key: "Breusch–Pagan", value: test(st["bp"], st["bp_p"]) },
        { key: "Jarque–Bera", value: test(st["jb"], st["jb_p"]) },
        { key: "Condition no.", value: fx(jNum(st["cond"]), 1) },
        { key: "Errors", value: jStr(st["cov"]) ?? DASH },
        { key: "Rows dropped (join)", value: String(jNum(st["dropped"]) ?? 0) },
      ]);
      const warns = (Array.isArray(st["warnings"]) ? (st["warnings"] as unknown[]) : []).map((w) => note(`⚠ ${String(w)}`));
      const detail = `${y?.display ?? "y"} on ${xs.map((x) => x.display).join(", ")} · ${tr} · ${FREQ_LABELS[freq]} · ${jStr(st["start"]) ?? DASH} to ${jStr(st["end"]) ?? DASH}`;
      const extra = [block("Coefficients", coefs.el), fit.el, ...warns, rawNote(st)];
      let series;
      if (view === "fit" || f === undefined) {
        series = [
          { spec: { id: "y", title: "y", token: "series-2" as const, pane: 0 }, points: line(f?.rows ?? [], "y") },
          { spec: { id: "fit", title: "Fitted", token: "accent" as const, width: 2 as const, pane: 0 }, points: line(f?.rows ?? [], "fitted") },
          { spec: { id: "resid", title: "Residual", token: "series-3" as const, pane: 1 }, points: line(f?.rows ?? [], "resid") },
        ];
      } else {
        const terms = [...new Set(f.rows.map((r) => str(r["name"])).filter((n): n is string => n !== null))];
        series = terms.map((t, i) => ({
          spec: { id: t, title: t === "const" ? "Constant" : nameOf(names, t), pane: t === "const" ? 1 : 0, ...(i === 1 ? { token: "accent" as const, width: 2 as const } : {}) },
          points: line(f.rows.filter((r) => str(r["name"]) === t), "coef"),
        }));
      }
      const drawn = chartDrawn(el, series, extra, detail, endMs(st));
      return { ...drawn, teardown: () => (drawn.teardown(), coefs.destroy(), fit.destroy()) };
    },
  });
}

// ---- SDIAG --------------------------------------------------------------------------------------------------

export function mountSdiag(container: HTMLElement, ctx: WidgetMountContext): Mounted {
  let tr: Tr = "RET";
  let window: Window = "5Y";
  return mountChartPanel(container, ctx, {
    className: "qp qp-sdiag",
    noun: "Statistical diagnostics",
    needsSecurity: true,
    emptyRest: "Diagnostics need at least 30 observations.",
    query: (figi) => {
      const params = withFrom(window, { transform: tr });
      return [
        { dataset: "sdiag.stats", key: figi, params },
        { dataset: "sdiag.hist", key: figi, params: { ...params, bins: "50" } },
        { dataset: "sdiag.acf", key: figi, params: { ...params, lags: "20" } },
      ];
    },
    toolbar: (api) =>
      toolbarOf(
        seg<Tr>(["RET", "PCT", "DIFF", "LEVEL"], tr, (x) => ((tr = x), api.reread()), { RET: "Log ret", PCT: "% ret", DIFF: "Diff", LEVEL: "Level" }),
        seg<Window>(WINDOWS, window, (x) => ((window = x), api.reread())),
      ),
    draw([s, h, a], el) {
      if (s === undefined) return null;
      const stats = table(
        [
          { id: "section", header: "", width: "92px", value: (r) => str(r["section"]) },
          { id: "name", header: "Statistic", value: (r) => str(r["name"]) },
          { id: "value", header: "Value", align: "right", value: (r) => num(r["value"]), render: (r) => span(fx(num(r["value"]), 4)) },
          { id: "p", header: "p", align: "right", value: (r) => num(r["p"]), render: (r) => span(pval(num(r["p"]))), tone: (r) => ((num(r["p"]) ?? 1) < 0.05 ? "accent" : "neutral") },
          { id: "reading", header: "Reading", value: (r) => str(r["reading"]) },
        ],
        s.rows,
        (r, i) => `${str(r["name"]) ?? ""}-${i}`,
      );
      const acf = table(
        [
          { id: "lag", header: "Lag", align: "right", value: (r) => num(r["lag"]) },
          { id: "acf", header: "ACF x", align: "right", value: (r) => num(r["acf"]), render: (r) => span(fx(num(r["acf"]))) },
          { id: "qp", header: "Ljung–Box p", align: "right", value: (r) => num(r["q_p"]), render: (r) => span(pval(num(r["q_p"]))) },
          { id: "acf2", header: "ACF x²", align: "right", value: (r) => num(r["acf_sq"]), render: (r) => span(fx(num(r["acf_sq"]))) },
          { id: "q2p", header: "McLeod–Li p", align: "right", value: (r) => num(r["q_sq_p"]), render: (r) => span(pval(num(r["q_sq_p"]))) },
        ],
        a?.rows ?? [],
        (r) => String(num(r["lag"]) ?? 0),
      );
      const pctLabel = tr === "RET" || tr === "PCT";
      const hist = histogramSvg(bins(h?.rows ?? []), { label: (v) => (pctLabel ? `${fmtSigned(v * 100, 1)}%` : fmtNumber(v, { dp: 2 })) });
      const st = s.status;
      const warn = tr === "LEVEL" ? [note("⚠ Hurst, variance ratio and normality on price levels are meaningless: use returns.")] : [];
      el.append(block("Distribution vs normal", boxed(hist)), block("Tests", stats.el), block("Autocorrelation", acf.el), ...warn, rawNote(st));
      return { teardown: () => (stats.destroy(), acf.destroy()), detail: `${jNum(st["n"]) ?? 0} obs · ${jStr(st["transform"]) ?? tr} · ${jStr(st["start"]) ?? DASH} to ${jStr(st["end"]) ?? DASH}`, knownAtMs: endMs(st) };
    },
  });
}

// ---- VOLS ---------------------------------------------------------------------------------------------------

const STATES = ["Calm", "Transition", "Stress"] as const;

export function mountVols(container: HTMLElement, ctx: WidgetMountContext): Mounted {
  let years = "10";
  return mountChartPanel(container, ctx, {
    className: "qp qp-vols",
    noun: "Volatility state",
    needsSecurity: true,
    emptyRest: "The GARCH fit needs at least 250 daily returns.",
    query: (figi) => [{ dataset: "vols.timeline", key: figi, params: { years } }],
    toolbar: (api) => toolbarOf(seg(["3", "5", "10", "20"], years, (x) => ((years = x), api.reread()), { "3": "3Y", "5": "5Y", "10": "10Y", "20": "20Y" })),
    draw([d], el) {
      if (d === undefined) return null;
      const st = d.status;
      const state = jStr(st["state"]) ?? DASH;
      const head = kv([
        { key: "State", value: state, tone: state === "Stress" ? "down" : state === "Calm" ? "up" : "warn" },
        { key: "σ next session (ann.)", value: shareOf(jNum(st["sigma"])) },
        { key: "Δ vs D-1", value: (() => { const a = jNum(st["sigma"]); const b = jNum(st["sigma_prev"]); return a === null || b === null ? DASH : `${fmtSigned((a - b) * 100, 2)} pp`; })() },
        { key: "Percentile", value: fx(jNum(st["percentile"]), 0) },
        { key: "Thresholds p50 / p85", value: `${shareOf(jNum(st["p50"]))} / ${shareOf(jNum(st["p85"]))}` },
        { key: "σ∞ (ann.)", value: shareOf(jNum(st["sigma_inf"])) },
        { key: "α / β / α+β", value: `${fx(jNum(st["alpha"]))} / ${fx(jNum(st["beta"]))} / ${fx(jNum(st["persistence"]))}` },
        { key: "Half-life", value: jNum(st["half_life"]) === null ? DASH : `${fmtNumber(jNum(st["half_life"]), { dp: 1 })} sessions` },
      ]);
      const tm = Array.isArray(st["transition"]) ? (st["transition"] as unknown[][]) : [];
      const dur = Array.isArray(st["duration"]) ? (st["duration"] as unknown[]) : [];
      const rows: Row[] = STATES.map((s, i) => ({ from: s, c: jNum(tm[i]?.[0]), t: jNum(tm[i]?.[1]), x: jNum(tm[i]?.[2]), d: jNum(dur[i]) }));
      const trans = table(
        [
          { id: "from", header: "From \\ to", value: (r) => str(r["from"]) },
          ...(["c", "t", "x"] as const).map((k, i): Column<Row> => ({ id: k, header: STATES[i] ?? k, align: "right", value: (r) => num(r[k]), render: (r) => span(shareOf(num(r[k]))) })),
          { id: "d", header: "Expected stay", align: "right", value: (r) => num(r["d"]), render: (r) => span(num(r["d"]) === null ? DASH : `${fmtNumber(num(r["d"]), { dp: 1 })} d`) },
        ],
        rows,
        (r) => str(r["from"]) ?? "",
      );
      const series = [
        { spec: { id: "sigma", title: "GARCH σ (ann., %)", token: "accent" as const, width: 2 as const, pane: 0, percent: true }, points: line(d.rows, "sigma", 100) },
        { spec: { id: "rv", title: "Realised 21D (%)", token: "series-2" as const, pane: 0, percent: true }, points: line(d.rows, "realized21", 100) },
        { spec: { id: "close", title: "Close", token: "series-3" as const, pane: 1 }, points: line(d.rows, "close") },
      ];
      const extra = [head.el, block("Transition matrix P(next | today)", trans.el), note("GARCH(1,1) by Gaussian quasi-likelihood on daily log returns (variance targeting). Calm below the window's 50th percentile of σ, Transition to the 85th, Stress above."), rawNote(st)];
      const drawn = chartDrawn(el, series, extra, `${state} · to ${lastDate(d.rows)}`, lastDateMs(d.rows), { className: "cj-chart--tall" });
      return { ...drawn, teardown: () => (drawn.teardown(), head.destroy(), trans.destroy()) };
    },
  });
}

// ---- DRAW ---------------------------------------------------------------------------------------------------

export function mountDraw(container: HTMLElement, ctx: WidgetMountContext): Mounted {
  let years = "10";
  let h = "63";
  let dd = "10";
  return mountChartPanel(container, ctx, {
    className: "qp qp-draw",
    noun: "Drawdown stress signal",
    needsSecurity: true,
    emptyRest: "The signal needs at least a year of stored daily bars.",
    query: (figi) => [{ dataset: "draw.history", key: figi, params: { years, h, dd } }],
    toolbar: (api) =>
      toolbarOf(
        seg(["5", "10", "20"], years, (x) => ((years = x), api.reread()), { "5": "5Y", "10": "10Y", "20": "20Y" }),
        seg(["21", "63", "126"], h, (x) => ((h = x), api.reread()), { "21": "H21", "63": "H63", "126": "H126" }),
        seg(["5", "10", "20"], dd, (x) => ((dd = x), api.reread()), { "5": "DD5", "10": "DD10", "20": "DD20" }),
      ),
    draw([d], el) {
      if (d === undefined) return null;
      const st = d.status;
      const level = jStr(st["level"]) ?? DASH;
      const head = kv([
        { key: "Signal (0–100)", value: fx(jNum(st["signal"]), 0), tone: level === "High" || level === "Elevated" ? "down" : level === "Low" ? "up" : "warn" },
        { key: "Level", value: level },
        { key: "GARCH vol percentile", value: fx(jNum(st["garch_pct"]), 0) },
        { key: "3M momentum (inverted pct.)", value: fx(jNum(st["momentum_pct"]), 0) },
        { key: "As of", value: jStr(st["as_of_date"]) ?? DASH },
      ]);
      const th = table(
        [
          { id: "t", header: "Signal ≥", align: "right", value: (r) => num(r["threshold"]) },
          { id: "n", header: "Days", align: "right", value: (r) => num(r["signals"]) },
          { id: "hit", header: "Hit rate", align: "right", value: (r) => num(r["hit_rate"]), render: (r) => span(shareOf(num(r["hit_rate"]))) },
          { id: "base", header: "Base rate", align: "right", value: (r) => num(r["base_rate"]), render: (r) => span(shareOf(num(r["base_rate"]))) },
          { id: "lift", header: "Lift", align: "right", value: (r) => num(r["lift"]), render: (r) => span(fx(num(r["lift"]), 2)) },
          { id: "cov", header: "Coverage", align: "right", value: (r) => num(r["coverage"]), render: (r) => span(shareOf(num(r["coverage"]))) },
        ],
        (Array.isArray(st["thresholds"]) ? st["thresholds"] : []) as Row[],
        (r) => String(num(r["threshold"]) ?? 0),
      );
      const bk = table(
        [
          { id: "l", header: "Band", value: (r) => str(r["label"]) },
          { id: "n", header: "Days", align: "right", value: (r) => num(r["n"]) },
          { id: "e", header: "Event rate", align: "right", value: (r) => num(r["event_rate"]), render: (r) => span(shareOf(num(r["event_rate"]))) },
          { id: "m", header: "Mean fwd drawdown", align: "right", value: (r) => num(r["mean_fwd_dd"]), render: (r) => span(pctOf(num(r["mean_fwd_dd"]))), tone: () => "down" },
        ],
        (Array.isArray(st["buckets"]) ? st["buckets"] : []) as Row[],
        (r) => str(r["label"]) ?? "",
      );
      const missing = (Array.isArray(st["components_missing"]) ? (st["components_missing"] as unknown[]) : []).map(String);
      const series = [
        { spec: { id: "signal", title: "Stress signal", token: "accent" as const, width: 2 as const, pane: 0 }, points: line(d.rows, "signal") },
        { spec: { id: "close", title: "Close", token: "series-2" as const, pane: 1 }, points: line(d.rows, "close") },
        { spec: { id: "fdd", title: `Forward drawdown H${h} (%)`, token: "down" as const, pane: 2, percent: true }, points: line(d.rows, "fwd_drawdown", 100) },
      ];
      const extra = [
        head.el,
        block(`Signal vs drops of ${dd}% or more within ${h} sessions`, th.el),
        block("By band", bk.el),
        note("Mean of the available components: GARCH volatility (expanding percentile) and 3-month momentum (percentile, inverted). In-sample description, not a validated trading rule (GARCH sees the whole window; forward windows overlap)."),
        ...(missing.length > 0 ? [note(`Not available yet: ${missing.join(", ")}.`)] : []),
        rawNote(st),
      ];
      const drawn = chartDrawn(el, series, extra, `${level} · to ${lastDate(d.rows)}`, lastDateMs(d.rows), { className: "cj-chart--tall" });
      return { ...drawn, teardown: () => (drawn.teardown(), head.destroy(), th.destroy(), bk.destroy()) };
    },
  });
}

// ---- ANOM ---------------------------------------------------------------------------------------------------

export function mountAnom(container: HTMLElement, ctx: WidgetMountContext): Mounted {
  let members: Listing[] = [];
  let all = false;
  let z = "2.5";
  let list: Listing[] = [];
  return mountChartPanel(container, ctx, {
    className: "qp qp-anom",
    noun: "Abnormal moves",
    needsSecurity: false,
    emptyRest: "No listing has enough stored history (62 sessions).",
    query(figi) {
      list = withSecurity(ctx, figi, members).slice(0, 80);
      if (list.length === 0) return { lead: "Abnormal moves needs a universe.", rest: "Type up to 80 listings in the toolbar (e.g. PETR4 B3, VALE3 B3) and press Enter." };
      return [{ dataset: "anom.scan", key: "*", params: { members: list.map((l) => l.figi).join(","), z } }];
    },
    toolbar(api) {
      const input = otherInput(api, "Universe", "PETR4 B3, VALE3 B3, ITUB4 B3", ctx.modifier ?? "", (ids) => ((members = ids), api.reread()), true);
      resolveInitial(api, ctx.modifier, (ids) => (members = ids));
      const zf = field("Z", z, "2.5", (v) => {
        if (Number.isFinite(Number(v)) && Number(v) > 0) {
          z = v.trim();
          api.reread();
        }
      });
      return toolbarOf(input, zf, seg<"flagged" | "all">(["flagged", "all"], all ? "all" : "flagged", (x) => ((all = x === "all"), api.reread()), { flagged: "Flagged", all: "All" }));
    },
    draw([d], el) {
      if (d === undefined) return null;
      const names = namesOf(list);
      const rows = d.rows.filter((r) => all || (num(r["flag_count"]) ?? 0) > 0 || num(r["stale"]) === 1);
      const t = table(
        [
          { id: "key", header: "Security", value: (r) => nameOf(names, str(r["key"])) },
          { id: "flags", header: "Flags", value: (r) => (num(r["stale"]) === 1 ? "no trade in the last session" : str(r["flags"]) || DASH), tone: (r) => (num(r["stale"]) === 1 ? "warn" : (num(r["flag_count"]) ?? 0) > 0 ? "accent" : "neutral") },
          { id: "ret", header: "Return", align: "right", value: (r) => num(r["ret"]), render: (r) => span(pctOf(num(r["ret"]), 2)), tone: (r) => toneOf(num(r["ret"])) },
          { id: "z", header: "z (60D σ)", align: "right", value: (r) => num(r["z"]), render: (r) => span(fx(num(r["z"]), 2)) },
          { id: "rv", header: "Value / 20D", align: "right", value: (r) => num(r["rel_value"]), render: (r) => span(num(r["rel_value"]) === null ? DASH : `${fmtNumber(num(r["rel_value"]), { dp: 1 })}×`) },
          { id: "gap", header: "Gap", align: "right", value: (r) => num(r["gap"]), render: (r) => span(pctOf(num(r["gap"]), 2)) },
          { id: "j", header: "σ5 / σ60", align: "right", value: (r) => num(r["jump"]), render: (r) => span(fx(num(r["jump"]), 2)) },
          { id: "date", header: "Session", value: (r) => str(r["date"]) },
        ],
        rows,
        (r) => str(r["key"]) ?? "",
      );
      const th = (d.status["thresholds"] ?? {}) as Json;
      const extra = [missingNote(d.status, names)].filter((x): x is HTMLElement => x !== null);
      el.append(
        rows.length === 0 ? note("Nothing crosses the thresholds in the last session. Choose All to see every reading.") : t.el,
        note(`Last session against each security's own history. Flags: Z |z| ≥ ${fx(jNum(th["z"]), 1)}, RV traded value ≥ ${fx(jNum(th["rv"]), 1)}× its 20-session mean, GAP |open / previous close − 1| ≥ ${pctOf(jNum(th["gap"]), 1)}, J σ5/σ60 ≥ ${fx(jNum(th["j"]), 1)}. End-of-day bars, not real time.`),
        ...extra,
        rawNote(d.status),
      );
      return { teardown: () => t.destroy(), detail: `${list.length} listings · session ${jStr(d.status["session"]) ?? DASH}`, knownAtMs: null };
    },
  });
}

// ---- EVTS ---------------------------------------------------------------------------------------------------

export const EVTS_WINDOWS = ["[−1,+1]", "[0,+5]", "[−5,+20]"] as const;

export function mountEvts(container: HTMLElement, ctx: WidgetMountContext): Mounted {
  let members: Listing[] = [];
  let bench: Listing | null = null;
  let dates = "";
  let timing: "amc" | "bmo" = "amc";
  let win = "-2:10";
  let list: Listing[] = [];
  return mountChartPanel(container, ctx, {
    className: "qp qp-evts",
    noun: "Event study",
    needsSecurity: false,
    emptyRest: "No event could be measured.",
    query(figi) {
      list = withSecurity(ctx, figi, members).slice(0, 20);
      if (list.length === 0 || bench === null || dates === "") return { lead: "Event study needs securities, a benchmark and event dates.", rest: "Type the benchmark (e.g. BOVA11 B3) and the dates (YYYY-MM-DD, comma-separated) in the toolbar." };
      const params = { members: list.map((l) => l.figi).join(","), bench: bench.figi, dates, timing, window: win };
      return [
        { dataset: "evts.events", key: "*", params },
        { dataset: "evts.path", key: "*", params },
      ];
    },
    toolbar(api) {
      const sec = otherInput(api, "Securities", "PETR4 B3, VALE3 B3", ctx.modifier ?? "", (ids) => ((members = ids), api.reread()), true);
      resolveInitial(api, ctx.modifier, (ids) => (members = ids));
      const bf = otherInput(api, "vs", "BOVA11 B3", "", (ids) => ((bench = ids[0] ?? null), api.reread()), false);
      const df = field("Dates", dates, "2025-09-15, 2025-11-03", (v) => {
        dates = v
          .split(",")
          .map((s) => s.trim())
          .filter((s) => /^\d{4}-\d{2}-\d{2}$/.test(s))
          .join(",");
        api.reread();
      });
      const wf = field("Window", win, "-2:10", (v) => {
        if (/^-?\d+:-?\d+$/.test(v.trim())) {
          win = v.trim();
          api.reread();
        }
      });
      return toolbarOf(sec, bf, df, wf, seg<"amc" | "bmo">(["amc", "bmo"], timing, (x) => ((timing = x), api.reread()), { amc: "After close", bmo: "Before open" }));
    },
    draw([e, p], el) {
      if (e === undefined) return null;
      const st = e.status;
      const names = namesOf(list);
      const custom = Array.isArray(st["custom"]) ? (st["custom"] as unknown[]).map(Number) : [-2, 10];
      const labels = [...EVTS_WINDOWS, `[${custom[0]},${custom[1]}] (own)`];
      const windows = (Array.isArray(st["windows"]) ? st["windows"] : []) as Row[];
      const agg = table(
        [
          { id: "w", header: "Window", value: (r) => labels[num(r["__i"]) ?? 0] ?? DASH },
          { id: "n", header: "N", align: "right", value: (r) => num(r["n"]) },
          { id: "mean", header: "Mean CAR", align: "right", value: (r) => num(r["mean"]), render: (r) => span(pctOf(num(r["mean"]), 2)), tone: (r) => toneOf(num(r["mean"])) },
          { id: "median", header: "Median", align: "right", value: (r) => num(r["median"]), render: (r) => span(pctOf(num(r["median"]), 2)) },
          { id: "t", header: "t (p)", align: "right", value: (r) => `${fx(num(r["t"]), 2)} (${pval(num(r["t_p"]))})` },
          { id: "patell", header: "Patell Z (p)", align: "right", value: (r) => `${fx(num(r["patell_z"]), 2)} (${pval(num(r["patell_p"]))})` },
          { id: "bmp", header: "BMP t (p)", align: "right", value: (r) => `${fx(num(r["bmp_t"]), 2)} (${pval(num(r["bmp_p"]))})` },
          { id: "pos", header: "% positive (sign p)", align: "right", value: (r) => `${shareOf(num(r["positive"]))} (${pval(num(r["sign_p"]))})` },
        ],
        windows,
        (_, i) => String(i),
      );
      const ev = table(
        [
          { id: "key", header: "Security", value: (r) => nameOf(names, str(r["key"])) },
          { id: "event", header: "Event", value: (r) => str(r["event"]) },
          { id: "day0", header: "Day 0", value: (r) => str(r["day0"]) },
          { id: "beta", header: "β", align: "right", value: (r) => num(r["beta"]), render: (r) => span(fx(num(r["beta"]), 2)) },
          ...[1, 2, 3, 4].map((k): Column<Row> => ({ id: `car_${k}`, header: `CAR ${labels[k - 1] ?? ""}`, align: "right", value: (r) => num(r[`car_${k}`]), render: (r) => span(pctOf(num(r[`car_${k}`]), 2)), tone: (r) => toneOf(num(r[`car_${k}`])) })),
          { id: "dropped", header: "Note", value: (r) => str(r["dropped"]) ?? "", tone: (r) => (str(r["dropped"]) === null ? "neutral" : "warn") },
        ],
        e.rows,
        (r, i) => `${str(r["key"]) ?? ""}-${str(r["event"]) ?? ""}-${i}`,
      );
      const scaled = (p?.rows ?? []).map((r) => ({ ...r, mean_car: (num(r["mean_car"]) ?? 0) * 100, lo: num(r["lo"]) === null ? null : (num(r["lo"]) ?? 0) * 100, hi: num(r["hi"]) === null ? null : (num(r["hi"]) ?? 0) * 100 }) as Row);
      const extra = [missingNote(st, names)].filter((x): x is HTMLElement => x !== null);
      el.append(
        block("Aggregate", agg.el),
        block("Mean CAR path (%, cumulated from day −10, ±1.96 s.e.)", boxed(pathSvg(scaled, "rel", "mean_car", "lo", "hi"))),
        block("Events", ev.el),
        note(`Market model on [−250, −30] sessions before day 0 against ${bench?.display ?? "the benchmark"}; abnormal return = return − (α + β·benchmark). ${timing === "amc" ? "After close: day 0 is the next session." : "Before open: day 0 is the event date."} Events within 5 sessions of an earlier one are merged; events with fewer than 100 estimation sessions are dropped.`),
        ...extra,
        rawNote(st),
      );
      return { teardown: () => (agg.destroy(), ev.destroy()), detail: `${jNum(st["kept"]) ?? 0} of ${jNum(st["events"]) ?? 0} events`, knownAtMs: null };
    },
  });
}

// ---- FCST ---------------------------------------------------------------------------------------------------

export const FCST_MODELS = ["AUTO", "NAIVE", "DRIFT", "SES", "HOLT", "DAMPED", "THETA", "ENS"] as const;
type FcstModel = (typeof FCST_MODELS)[number];

export function mountFcst(container: HTMLElement, ctx: WidgetMountContext): Mounted {
  let h = "20";
  let model: FcstModel = "AUTO";
  let freq: Freq = "D";
  let years = "5";
  let log = true;
  return mountChartPanel(container, ctx, {
    className: "qp qp-fcst",
    noun: "Forecast",
    needsSecurity: true,
    emptyRest: "The forecast needs at least 40 observations.",
    query: (figi): Query[] => {
      const params = { h, model, freq, years, log: log ? "1" : "0" };
      return [
        { dataset: "fcst.path", key: figi, params },
        { dataset: "fcst.models", key: figi, params },
      ];
    },
    toolbar: (api: PanelApi) =>
      toolbarOf(
        seg(["5", "20", "60", "120"], h, (x) => ((h = x), api.reread()), { "5": "h 5", "20": "h 20", "60": "h 60", "120": "h 120" }),
        seg<FcstModel>(FCST_MODELS, model, (x) => ((model = x), api.reread())),
        seg<Freq>(["D", "W", "M"], freq, (x) => ((freq = x), api.reread()), FREQ_LABELS),
        seg(["2", "5", "10"], years, (x) => ((years = x), api.reread()), { "2": "2Y", "5": "5Y", "10": "10Y" }),
        seg<"log" | "lin">(["log", "lin"], log ? "log" : "lin", (x) => ((log = x === "log"), api.reread()), { log: "Log", lin: "Level" }),
      ),
    draw([pth, m], el): Drawn | null {
      if (pth === undefined) return null;
      const st = pth.status;
      const models = table(
        [
          { id: "model", header: "Model", value: (r) => `${str(r["model"]) ?? ""}${num(r["selected"]) === 1 ? " ●" : ""}`, tone: (r) => (num(r["selected"]) === 1 ? "accent" : "neutral") },
          { id: "o", header: "Origins", align: "right", value: (r) => num(r["origins"]) },
          { id: "mae", header: "MAE", align: "right", value: (r) => num(r["mae"]), render: (r) => span(fx(num(r["mae"]), 3)) },
          { id: "rmse", header: "RMSE", align: "right", value: (r) => num(r["rmse"]), render: (r) => span(fx(num(r["rmse"]), 3)) },
          { id: "mape", header: "MAPE %", align: "right", value: (r) => num(r["mape"]), render: (r) => span(fx(num(r["mape"]), 2)) },
          { id: "mase", header: "MASE", align: "right", value: (r) => num(r["mase"]), render: (r) => span(fx(num(r["mase"]), 3)) },
        ],
        m?.rows ?? [],
        (r) => str(r["model"]) ?? "",
      );
      const series = [
        { spec: { id: "hi95", title: "95%", token: "series-4" as const, pane: 0 }, points: line(pth.rows, "hi95") },
        { spec: { id: "hi80", title: "80%", token: "series-3" as const, pane: 0 }, points: line(pth.rows, "hi80") },
        { spec: { id: "actual", title: "Close", token: "series-2" as const, pane: 0 }, points: line(pth.rows, "actual") },
        { spec: { id: "fc", title: `Forecast (${jStr(st["model"]) ?? model})`, token: "accent" as const, width: 2 as const, pane: 0 }, points: line(pth.rows, "forecast") },
        { spec: { id: "lo80", title: "", token: "series-3" as const, pane: 0 }, points: line(pth.rows, "lo80") },
        { spec: { id: "lo95", title: "", token: "series-4" as const, pane: 0 }, points: line(pth.rows, "lo95") },
      ];
      const extra = [
        block("Rolling-origin back-test (5 origins, models refitted)", models.el),
        note(`${jStr(st["model"]) ?? model}${st["auto"] === true ? " (lowest MASE)" : ""} on ${log ? "log closes" : "closes"}; 80% and 95% analytic intervals. Daily prices are close to a random walk: models rarely beat the naive forecast out of sample, and the band matters more than the line. Future dates are business days without the holiday calendar.`),
        rawNote(st),
      ];
      const drawn = chartDrawn(el, series, extra, `${jStr(st["model"]) ?? model} · h ${h} · ${jNum(st["n"]) ?? 0} obs to ${jStr(st["end"]) ?? DASH}`, endMs(st), { className: "cj-chart--tall" });
      return { ...drawn, teardown: () => (drawn.teardown(), models.destroy()) };
    },
  });
}

export type { Decoded };
