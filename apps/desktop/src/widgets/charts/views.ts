// The batch J chart family on the panel's linked security (SEAS, HRH, GV, GG, GR, HMS, GN) and the global
// custom index CIX. Every number comes from the host's kernels over stored raw daily bars; the panel only
// draws. Prices are raw (not split-adjusted): split-like moves are neutralised by the kernels and listed.
import type { WidgetMountContext } from "../../registry/contracts";
import { DataTable, type Column } from "../../ui/DataTable";
import { DASH, fmtNumber, fmtSigned, toneOf } from "../../ui/format";
import { KeyValue } from "../../ui/KeyValue";
import { Segmented } from "../../ui/Segmented";
import { parseListing } from "../core/data/host-sync";
import { block } from "../equities/shared";
import { createTimeChart, histogramSvg, SERIES_TOKENS, type SeriesSpec } from "./chart";
import { axisSec, bins, jNum, jStr, line, MONTH_COLUMNS, MONTH_NAMES, seasYears, splitsText, type Json, type Point } from "./data";
import { field, mountChartPanel, type Drawn, type Mounted, type PanelApi, type Toolbar } from "./frame";
import { num, str, type Row } from "../monitors/data/arrow";

export const note = (s: string): HTMLElement => {
  const el = document.createElement("div");
  el.className = "cj-note";
  el.textContent = s;
  return el;
};
export const span = (s: string): HTMLElement => {
  const el = document.createElement("span");
  el.textContent = s;
  return el;
};
export const pctOf = (v: number | null, dp = 1): string => (v === null ? DASH : `${fmtSigned(v * 100, dp)}%`);
export const shareOf = (v: number | null): string => (v === null ? DASH : `${fmtNumber(v * 100, { dp: 0 })}%`);

/** Epoch ms at the end of the last stored session (the freshness badge). */
export function lastDateMs(rows: readonly Row[]): number | null {
  for (let i = rows.length - 1; i >= 0; i--) {
    const d = str(rows[i]?.["date"]);
    if (d !== null) return Date.parse(`${d}T23:59:59Z`);
  }
  return null;
}
export const lastDate = (rows: readonly Row[]): string => {
  for (let i = rows.length - 1; i >= 0; i--) {
    const d = str(rows[i]?.["date"]);
    if (d !== null) return d;
  }
  return DASH;
};

const RAW_NOTE = "Raw stored daily closes known now (not dividend-adjusted).";
export function rawNote(status: Json): HTMLElement {
  const s = splitsText(status);
  return note(s === null ? RAW_NOTE : `${RAW_NOTE} ${s}.`);
}

// ---- windows ------------------------------------------------------------------------------------------------

export const WINDOWS = ["1Y", "3Y", "5Y", "10Y", "MAX"] as const;
export type Window = (typeof WINDOWS)[number];

/** `from` (YYYY-MM-DD) of a trailing window ending today, or null for MAX. */
export function fromOf(w: Window, nowMs: number): string | null {
  if (w === "MAX") return null;
  const years = Number(w.slice(0, -1));
  const d = new Date(nowMs);
  d.setUTCFullYear(d.getUTCFullYear() - years);
  return d.toISOString().slice(0, 10);
}
export const withFrom = (w: Window, p: Record<string, string> = {}): Record<string, string> => {
  const f = fromOf(w, Date.now());
  return f === null ? p : { ...p, from: f };
};

export function seg<T extends string>(items: readonly T[], active: T, onSelect: (v: T) => void, labels?: Readonly<Record<string, string>>): ReturnType<typeof Segmented> {
  return Segmented({ items: items.map((id) => ({ id, label: labels?.[id] ?? id })), activeId: active, size: "sm", onSelect: (id) => onSelect(id as T) });
}
export function toolbarOf(...parts: { el: HTMLElement; destroy(): void }[]): Toolbar {
  return { els: parts.map((p) => p.el), destroy: () => parts.forEach((p) => p.destroy()) };
}

/** A chart's drawn result (teardown destroys it). */
export function chartDrawn(el: HTMLElement, series: { spec: SeriesSpec; points: readonly Point[] }[], extra: HTMLElement[], detail: string, knownAtMs: number | null, opts: Parameters<typeof createTimeChart>[0] = {}, markers?: Parameters<ReturnType<typeof createTimeChart>["setSeries"]>[1]): Drawn {
  const chart = createTimeChart(opts);
  el.append(chart.el, ...extra);
  chart.setSeries(series, markers);
  return { teardown: () => chart.destroy(), detail, knownAtMs };
}

// ---- SEAS ---------------------------------------------------------------------------------------------------

type SeasView = "paths" | "months" | "weekdays";

export function mountSeas(container: HTMLElement, ctx: WidgetMountContext): Mounted {
  let view: SeasView = "paths";
  let years = "10";
  return mountChartPanel(container, ctx, {
    className: "cj-seas",
    noun: "Seasonality",
    needsSecurity: true,
    emptyRest: "Seasonality needs at least one full year of stored daily bars.",
    query: (figi) => [{ dataset: `seas.${view}`, key: figi, params: { years } }],
    toolbar(api) {
      const v = seg<SeasView>(["paths", "months", "weekdays"], view, (x) => ((view = x), api.reread()), { paths: "Year paths", months: "Monthly", weekdays: "Weekdays" });
      const y = seg(["5", "10", "20"], years, (x) => ((years = x), api.reread()), { "5": "5Y", "10": "10Y", "20": "20Y" });
      return toolbarOf(v, y);
    },
    draw([d], el) {
      if (d === undefined) return null;
      if (view === "paths") {
        const ys = seasYears(d.rows);
        if (ys.length === 0) return null;
        const current = ys[ys.length - 1]?.year;
        const series = ys.map((y, i): { spec: SeriesSpec; points: Point[] } => ({
          spec: { id: String(y.year), title: String(y.year), percent: true, ...(y.year === current ? { token: "accent" as const, width: 2 as const } : { token: SERIES_TOKENS[i % SERIES_TOKENS.length] ?? "series-1" }) },
          points: y.points.map((p) => ({ time: axisSec(p.day), value: p.change * 100 })),
        }));
        return chartDrawn(el, series, [note("Each year's path: % change from the previous year's last close, on a shared calendar axis. The current year is bold."), rawNote(d.status)], `${ys.length} years · to ${lastDate(d.rows)}`, lastDateMs(d.rows), { dayMonthOnly: true });
      }
      if (view === "months") {
        const rows = d.rows;
        const columns: Column<Row>[] = [
          { id: "label", header: "", width: "64px", value: (r) => str(r["label"]) },
          ...MONTH_COLUMNS.map((c, i): Column<Row> => ({
            id: c,
            header: MONTH_NAMES[i] ?? c,
            align: "right",
            value: (r) => num(r[c]),
            render: (r) => span(cellText(r, c)),
            tone: (r) => (str(r["label"]) === "Count" || str(r["label"]) === "% Up" ? "neutral" : toneOf(num(r[c]))),
          })),
          { id: "total", header: "Year", align: "right", value: (r) => num(r["total"]), render: (r) => span(cellText(r, "total")), tone: (r) => (str(r["label"]) === "Count" || str(r["label"]) === "% Up" ? "neutral" : toneOf(num(r["total"]))) },
        ];
        const ordered = [...rows.filter((r) => r["stat"] === "1"), ...rows.filter((r) => r["stat"] !== "1").reverse()];
        const t = DataTable<Row>({ columns, rows: ordered, rowKey: (r) => str(r["label"]) ?? "", size: "xs" });
        el.append(block("Monthly returns", t.el), note("Month-end to month-end returns; Mean, Median, % Up and Count over the complete months only (the open month is excluded)."), rawNote(d.status));
        return { teardown: () => t.destroy(), detail: `to ${lastDate(rows)}`, knownAtMs: null };
      }
      const columns: Column<Row>[] = [
        { id: "weekday", header: "Weekday", width: "96px", value: (r) => str(r["weekday"]) },
        { id: "mean", header: "Mean", align: "right", value: (r) => num(r["mean"]), render: (r) => span(pctOf(num(r["mean"]), 3)), tone: (r) => toneOf(num(r["mean"])) },
        { id: "median", header: "Median", align: "right", value: (r) => num(r["median"]), render: (r) => span(pctOf(num(r["median"]), 3)), tone: (r) => toneOf(num(r["median"])) },
        { id: "hit", header: "% Up", align: "right", value: (r) => num(r["hit_rate"]), render: (r) => span(shareOf(num(r["hit_rate"]))) },
        { id: "count", header: "Days", align: "right", value: (r) => num(r["count"]) },
      ];
      const t = DataTable<Row>({ columns, rows: d.rows, rowKey: (r) => str(r["weekday"]) ?? "", size: "xs" });
      el.append(block("Daily return by weekday", t.el), rawNote(d.status));
      return { teardown: () => t.destroy(), detail: "weekday profile", knownAtMs: null };
    },
  });
}

function cellText(r: Row, c: string): string {
  const v = num(r[c]);
  const label = str(r["label"]);
  if (label === "Count") return v === null ? DASH : String(v);
  if (label === "% Up") return shareOf(v);
  return pctOf(v);
}

// ---- HRH ----------------------------------------------------------------------------------------------------

type HrhFreq = "daily" | "weekly" | "monthly";

export const HRH_STATS: readonly { key: string; label: string; kind: "pct" | "num" | "share" }[] = [
  { key: "n", label: "Returns", kind: "num" },
  { key: "mean", label: "Mean", kind: "pct" },
  { key: "stdev", label: "Std dev", kind: "pct" },
  { key: "ann_vol", label: "Vol (ann.)", kind: "pct" },
  { key: "skew", label: "Skew", kind: "num" },
  { key: "kurtosis", label: "Excess kurtosis", kind: "num" },
  { key: "jarque_bera", label: "Jarque-Bera", kind: "num" },
  { key: "tail_2s", label: "Beyond ±2σ", kind: "share" },
  { key: "p05", label: "5th pct", kind: "pct" },
  { key: "p50", label: "Median", kind: "pct" },
  { key: "p95", label: "95th pct", kind: "pct" },
  { key: "min", label: "Worst", kind: "pct" },
  { key: "max", label: "Best", kind: "pct" },
  { key: "var95", label: "VaR 95", kind: "pct" },
  { key: "cvar95", label: "CVaR 95", kind: "pct" },
  { key: "last", label: "Latest", kind: "pct" },
  { key: "last_z", label: "Latest z", kind: "num" },
  { key: "last_rank", label: "Latest pct rank", kind: "share" },
];

export function mountHrh(container: HTMLElement, ctx: WidgetMountContext): Mounted {
  let freq: HrhFreq = "daily";
  let window: Window = "3Y";
  return mountChartPanel(container, ctx, {
    className: "cj-hrh",
    noun: "Return histogram",
    needsSecurity: true,
    emptyRest: "No returns in this window.",
    query: (figi) => [{ dataset: "hrh.histogram", key: figi, params: { freq, window, bins: "50" } }],
    toolbar(api) {
      const f = seg<HrhFreq>(["daily", "weekly", "monthly"], freq, (x) => ((freq = x), api.reread()), { daily: "Daily", weekly: "Weekly", monthly: "Monthly" });
      const w = seg<Window>(WINDOWS, window, (x) => ((window = x), api.reread()));
      return toolbarOf(f, w);
    },
    draw([d], el) {
      if (d === undefined) return null;
      const bs = bins(d.rows);
      if (bs.length === 0) return null;
      const stats = (d.status["stats"] ?? {}) as Json;
      const svg = histogramSvg(bs, { highlight: jNum(stats["last"]), label: (v) => `${(v * 100).toFixed(1)}%` });
      const kv = KeyValue({
        dense: true,
        groups: [
          {
            rows: HRH_STATS.map((s) => {
              const v = jNum(stats[s.key]);
              const value = s.kind === "pct" ? pctOf(v, 2) : s.kind === "share" ? shareOf(v) : fmtNumber(v, { dp: s.key === "n" ? 0 : 2 });
              return { key: s.label, value, tone: s.key === "last" ? toneOf(v) : ("neutral" as const) };
            }),
          },
        ],
      });
      const row = document.createElement("div");
      row.className = "cj-row";
      const left = block(`${freq[0]?.toUpperCase()}${freq.slice(1)} returns · ${window}`);
      left.append(svg);
      row.append(left, kv.el);
      el.append(row, note("Bars: count of returns per bin; line: the normal distribution with the same mean and deviation; vertical rule: the latest return."), rawNote(d.status));
      const end = jStr(d.status["end"]);
      return { teardown: () => kv.destroy(), detail: `${jNum(stats["n"]) ?? 0} returns · ${jStr(d.status["start"]) ?? DASH} to ${end ?? DASH}`, knownAtMs: end === null ? null : Date.parse(`${end}T23:59:59Z`) };
    },
  });
}

// ---- GV -----------------------------------------------------------------------------------------------------

export function mountGv(container: HTMLElement, ctx: WidgetMountContext): Mounted {
  let window: Window = "3Y";
  return mountChartPanel(container, ctx, {
    className: "cj-gv",
    noun: "Volatility",
    needsSecurity: true,
    emptyRest: "Volatility needs at least 11 stored daily bars.",
    query: (figi) => [{ dataset: "gv.vol", key: figi, params: withFrom(window) }],
    toolbar(api) {
      return toolbarOf(seg<Window>(WINDOWS, window, (x) => ((window = x), api.reread())));
    },
    draw([d], el) {
      if (d === undefined) return null;
      const series = [
        { spec: { id: "close", title: "Close", token: "text" as const, pane: 0 }, points: line(d.rows, "close") },
        { spec: { id: "vol10", title: "10D", pane: 1, percent: true }, points: line(d.rows, "vol10", 100) },
        { spec: { id: "vol20", title: "20D", pane: 1, percent: true, width: 2 as const }, points: line(d.rows, "vol20", 100) },
        { spec: { id: "vol60", title: "60D", pane: 1, percent: true }, points: line(d.rows, "vol60", 100) },
        { spec: { id: "vol120", title: "120D", pane: 1, percent: true }, points: line(d.rows, "vol120", 100) },
        { spec: { id: "park", title: "Parkinson 20D", pane: 1, percent: true }, points: line(d.rows, "parkinson20", 100) },
      ];
      return chartDrawn(el, series, [note("Annualised realized volatility (close-to-close log returns, 252 days) and the Parkinson high-low estimator. Implied volatility needs an options feed and is not shown."), rawNote(d.status)], `to ${lastDate(d.rows)}`, lastDateMs(d.rows), { className: "cj-chart--tall" });
    },
  });
}

// ---- GG -----------------------------------------------------------------------------------------------------

export function mountGg(container: HTMLElement, ctx: WidgetMountContext): Mounted {
  let window: Window = "3Y";
  return mountChartPanel(container, ctx, {
    className: "cj-gg",
    noun: "Composite chart",
    needsSecurity: true,
    emptyRest: "No daily bars are stored for this listing yet.",
    query: (figi) => [{ dataset: "gg.panels", key: figi, params: withFrom(window) }],
    toolbar(api) {
      return toolbarOf(seg<Window>(WINDOWS, window, (x) => ((window = x), api.reread())));
    },
    draw([d], el) {
      if (d === undefined) return null;
      const series = [
        { spec: { id: "close", title: "Close", token: "text" as const, pane: 0 }, points: line(d.rows, "close") },
        { spec: { id: "sma50", title: "SMA 50", token: "series-1" as const, pane: 0 }, points: line(d.rows, "sma50") },
        { spec: { id: "sma200", title: "SMA 200", token: "series-2" as const, pane: 0 }, points: line(d.rows, "sma200") },
        { spec: { id: "volume", title: "Volume", kind: "histogram" as const, token: "series-3" as const, pane: 1 }, points: line(d.rows, "volume") },
        { spec: { id: "vol20", title: "Vol 20D", token: "series-4" as const, pane: 2, percent: true }, points: line(d.rows, "vol20", 100) },
        { spec: { id: "dd", title: "Drawdown", token: "down" as const, pane: 3, percent: true }, points: line(d.rows, "drawdown", 100) },
      ];
      return chartDrawn(el, series, [rawNote(d.status)], `to ${lastDate(d.rows)}`, lastDateMs(d.rows), { className: "cj-chart--tall" });
    },
  });
}

// ---- GR / HMS (other listings) ------------------------------------------------------------------------------

/** One "other listing" input: resolves the typed listing, syncs its bars and re-reads. */
export function otherInput(api: PanelApi, label: string, placeholder: string, initial: string, onResolved: (ids: { figi: string; display: string }[]) => void, many: boolean): { el: HTMLElement; destroy(): void } {
  const msg = document.createElement("span");
  msg.className = "cj-field__msg";
  const f = field(label, initial, placeholder, (text) => {
    const parts = (many ? text.split(",") : [text]).map((t) => t.trim()).filter((t) => t !== "");
    if (parts.length === 0) {
      msg.textContent = "";
      onResolved([]);
      return;
    }
    msg.textContent = "Resolving…";
    void Promise.all(parts.map((p) => api.addListing(p))).then((res) => {
      if (!api.alive()) return;
      const ok = res.filter((r): r is { figi: string; display: string } => "figi" in r);
      const bad = res.find((r): r is { error: string } => "error" in r);
      msg.textContent = bad?.error ?? "";
      onResolved(ok);
    });
  });
  const wrap = document.createElement("span");
  wrap.className = "cj-field__wrap";
  wrap.append(f.el, msg);
  return { el: wrap, destroy: () => f.destroy() };
}

export function mountGr(container: HTMLElement, ctx: WidgetMountContext): Mounted {
  let window: Window = "3Y";
  let other: { figi: string; display: string } | null = null;
  const initial = ctx.modifier ?? "";
  return mountChartPanel(container, ctx, {
    className: "cj-gr",
    noun: "Ratio chart",
    needsSecurity: true,
    emptyRest: "The two listings share no stored session in this window.",
    query: (figi) =>
      other === null
        ? { lead: "Ratio chart needs a second listing.", rest: "Type it in the toolbar (e.g. VALE3 B3) and press Enter." }
        : [{ dataset: "gr.ratio", key: figi, params: withFrom(window, { other: other.figi, z: "60" }) }],
    toolbar(api) {
      const input = otherInput(api, "vs", "VALE3 B3", initial, (ids) => ((other = ids[0] ?? null), api.reread()), false);
      if (initial !== "") void api.addListing(initial).then((r) => ("figi" in r ? ((other = r), api.reread()) : undefined));
      return toolbarOf(input, seg<Window>(WINDOWS, window, (x) => ((window = x), api.reread())));
    },
    draw([d], el) {
      if (d === undefined) return null;
      const a = ctx.symbolDisplay ?? "A";
      const b = other?.display ?? "B";
      const series = [
        { spec: { id: "ratio", title: `${a} / ${b}`, token: "accent" as const, pane: 0, width: 2 as const }, points: line(d.rows, "ratio") },
        { spec: { id: "a", title: `${a} (=100)`, token: "series-1" as const, pane: 1 }, points: line(d.rows, "a_rebased") },
        { spec: { id: "b", title: `${b} (=100)`, token: "series-2" as const, pane: 1 }, points: line(d.rows, "b_rebased") },
        { spec: { id: "spread", title: "Spread", token: "series-3" as const, pane: 2 }, points: line(d.rows, "spread") },
        { spec: { id: "z", title: "Ratio z (60D)", token: "series-4" as const, pane: 3 }, points: line(d.rows, "ratio_z") },
      ];
      return chartDrawn(el, series, [note("Ratio and spread of the raw closes on common sessions; both rebased to 100 at the first common session; z-score of the ratio over 60 sessions."), rawNote(d.status)], `${a} vs ${b} · to ${lastDate(d.rows)}`, lastDateMs(d.rows), { className: "cj-chart--tall" });
    },
  });
}

export function mountHms(container: HTMLElement, ctx: WidgetMountContext): Mounted {
  let window: Window = "1Y";
  let others: { figi: string; display: string }[] = [];
  return mountChartPanel(container, ctx, {
    className: "cj-hms",
    noun: "Multi-security chart",
    needsSecurity: true,
    emptyRest: "No stored session is common to these listings in this window.",
    query: (figi) => [{ dataset: "hms.rebased", key: figi, params: withFrom(window, others.length === 0 ? {} : { others: others.map((o) => o.figi).join(",") }) }],
    toolbar(api) {
      const input = otherInput(api, "Compare", "VALE3 B3, ITUB4 B3", ctx.modifier ?? "", (ids) => ((others = ids.slice(0, 9)), api.reread()), true);
      return toolbarOf(input, seg<Window>(WINDOWS, window, (x) => ((window = x), api.reread())));
    },
    draw([d], el) {
      if (d === undefined) return null;
      const names = new Map<string, string>([[ctx.canonicalFigi ?? "", ctx.symbolDisplay ?? "Security"], ...others.map((o): [string, string] => [o.figi, o.display])]);
      const keys = [...new Set(d.rows.map((r) => str(r["key"])).filter((k): k is string => k !== null))];
      const series = keys.map((k, i) => ({
        spec: { id: k, title: names.get(k) ?? k, ...(i === 0 ? { token: "accent" as const, width: 2 as const } : {}) },
        points: line(d.rows.filter((r) => r["key"] === k), "value"),
      }));
      const missing = Array.isArray(d.status["missing"]) ? (d.status["missing"] as unknown[]).map((m) => names.get(String(m)) ?? String(m)) : [];
      const extra = [note("Raw closes rebased to 100 at the first session common to every listing.")];
      if (missing.length > 0) extra.push(note(`Not synced yet: ${missing.join(", ")}. They appear after their first sync.`));
      extra.push(rawNote(d.status));
      return chartDrawn(el, series, extra, `${keys.length} listings · to ${lastDate(d.rows)}`, lastDateMs(d.rows));
    },
  });
}

// ---- GN -----------------------------------------------------------------------------------------------------

export function mountGn(container: HTMLElement, ctx: WidgetMountContext): Mounted {
  let window: Window = "1Y";
  const listing = parseListing(ctx.symbolDisplay ?? "");
  return mountChartPanel(container, ctx, {
    className: "cj-gn",
    noun: "News chart",
    needsSecurity: true,
    emptyRest: "No daily bars are stored for this listing yet.",
    query: (figi) => {
      const price = { dataset: "gg.panels", key: figi, params: withFrom(window) };
      if (listing === null) return [price];
      const params: Record<string, string> = { symbol: listing.ticker };
      if (listing.exchange !== null) params["exchange"] = listing.exchange;
      return [price, { dataset: "gn.markers", key: figi, params }];
    },
    toolbar(api) {
      return toolbarOf(seg<Window>(["1Y", "3Y", "5Y"] as const as unknown as Window[], window, (x) => ((window = x), api.reread())));
    },
    draw([p, n], el) {
      if (p === undefined) return null;
      const closes = line(p.rows, "close");
      if (closes.length === 0) return null;
      const first = closes[0]?.time ?? 0;
      const news = (n?.rows ?? []).filter((r) => {
        const t = Date.parse(`${str(r["date"]) ?? ""}T00:00:00Z`) / 1000;
        return Number.isFinite(t) && t >= first;
      });
      const perDay = new Map<number, number>();
      for (const r of news) {
        const t = Date.parse(`${str(r["date"])}T00:00:00Z`) / 1000;
        perDay.set(t, (perDay.get(t) ?? 0) + 1);
      }
      const markers = [...perDay.entries()].sort((a, b) => a[0] - b[0]).map(([time, c]) => ({ time, text: c > 1 ? String(c) : "" }));
      const list = document.createElement("ol");
      list.className = "cj-news";
      for (const r of [...news].reverse().slice(0, 60)) {
        const li = document.createElement("li");
        const d = document.createElement("span");
        d.className = "cj-news__date";
        d.textContent = str(r["date"]) ?? "";
        const t = document.createElement("span");
        t.className = "cj-news__headline";
        t.textContent = str(r["headline"]) ?? "";
        const url = str(r["url"]);
        if (url !== null && url.startsWith("https://") && ctx.openExternalUrl !== undefined) {
          t.classList.add("is-link");
          t.addEventListener("click", () => ctx.openExternalUrl?.(url));
        }
        const s = document.createElement("span");
        s.className = "cj-news__source";
        s.textContent = str(r["source"]) ?? "";
        li.append(d, t, s);
        list.append(li);
      }
      const extra: HTMLElement[] = [];
      if (n === undefined) extra.push(note("News needs the listing's exchange (e.g. PETR4 B3)."));
      else if (news.length === 0) extra.push(note(sourcesText(n.status) ?? "No stored story about this listing in the window."));
      else extra.push(block(`Stories (${news.length})`, list));
      extra.push(note("Markers: sessions with stories (the number when more than one). A story after the close lands on the next session."), rawNote(p.status));
      return chartDrawn(el, [{ spec: { id: "close", title: "Close", token: "text", width: 1 }, points: closes }], extra, `${news.length} stories · to ${lastDate(p.rows)}`, lastDateMs(p.rows), { className: "cj-chart--short" }, markers);
    },
  });
}

function sourcesText(status: Json): string | null {
  const sources = Array.isArray(status["sources"]) ? (status["sources"] as Json[]) : [];
  const off = sources.filter((s) => jStr(s["state"]) !== "ok");
  if (sources.length > 0 && off.length === sources.length) {
    const personal = off.some((s) => s["personal_use"] === true);
    return personal ? "No news source is on. Turn on personal-use sources in Settings (unofficial, delayed, never redistributed)." : "No news source answered.";
  }
  return null;
}

// ---- CIX ----------------------------------------------------------------------------------------------------

type Weighting = "equal" | "price" | "inverse_vol";
type Rebalance = "none" | "M" | "Q" | "A";
export const CIX_NS = "charts.cix";

export function mountCix(container: HTMLElement, ctx: WidgetMountContext): Mounted {
  let members: { figi: string; display: string }[] = [];
  let weighting: Weighting = "equal";
  let rebalance: Rebalance = "Q";
  let window: Window = "3Y";
  let view: "index" | "members" = "index";
  const seed = [ctx.symbolDisplay, ctx.modifier].filter((s): s is string => s !== undefined && s !== "").join(", ");
  return mountChartPanel(container, ctx, {
    className: "cj-cix",
    noun: "Custom index",
    needsSecurity: false,
    emptyRest: "The members share no stored session in this window.",
    query: () =>
      members.length === 0
        ? { lead: "Custom index needs members.", rest: "Type up to 30 listings in the toolbar (e.g. PETR4 B3, VALE3 B3) and press Enter." }
        : [
            { dataset: "cix.index", key: "*", params: withFrom(window, { members: members.map((m) => m.figi).join(","), weighting, rebalance }) },
            { dataset: "cix.members", key: "*", params: withFrom(window, { members: members.map((m) => m.figi).join(","), weighting, rebalance }) },
          ],
    toolbar(api) {
      const apply = (ids: { figi: string; display: string }[]): void => {
        members = ids.slice(0, 30);
        void ctx.userState?.put(CIX_NS, "members", JSON.stringify(members.map((m) => m.display))).catch(() => undefined);
        api.reread();
      };
      const input = otherInput(api, "Members", "PETR4 B3, VALE3 B3", seed, apply, true);
      const restore = async (): Promise<void> => {
        let saved: string[] = [];
        try {
          const raw = await ctx.userState?.get(CIX_NS, "members");
          if (raw !== undefined) saved = (JSON.parse(raw) as unknown[]).filter((x): x is string => typeof x === "string");
        } catch {
          saved = [];
        }
        const texts = seed !== "" ? seed.split(",") : saved;
        if (texts.length === 0) return;
        const res = await Promise.all(texts.map((t) => api.addListing(t)));
        if (!api.alive()) return;
        members = res.filter((r): r is { figi: string; display: string } => "figi" in r);
        api.reread();
      };
      void restore();
      return toolbarOf(
        input,
        seg<Weighting>(["equal", "price", "inverse_vol"], weighting, (x) => ((weighting = x), api.reread()), { equal: "Equal", price: "Price", inverse_vol: "Inv. vol" }),
        seg<Rebalance>(["none", "M", "Q", "A"], rebalance, (x) => ((rebalance = x), api.reread()), { none: "Buy & hold", M: "Monthly", Q: "Quarterly", A: "Annual" }),
        seg<Window>(WINDOWS, window, (x) => ((window = x), api.reread())),
        seg<"index" | "members">(["index", "members"], view, (x) => ((view = x), api.reread()), { index: "Index", members: "Members" }),
      );
    },
    draw([lv, mb], el) {
      if (lv === undefined) return null;
      const st = lv.status;
      const kv = KeyValue({
        dense: true,
        groups: [
          {
            rows: [
              { key: "Total return", value: pctOf(jNum(st["total_return"])), tone: toneOf(jNum(st["total_return"])) },
              { key: "CAGR", value: pctOf(jNum(st["cagr"])), tone: toneOf(jNum(st["cagr"])) },
              { key: "Vol (ann.)", value: shareOf(jNum(st["ann_vol"])) },
              { key: "Max drawdown", value: pctOf(jNum(st["max_drawdown"])), tone: "down" },
              { key: "Rebalances", value: String(jNum(st["rebalances"]) ?? 0) },
            ],
          },
        ],
      });
      const names = new Map(members.map((m) => [m.figi, m.display]));
      const detail = `${members.length} members · ${jStr(st["start"]) ?? DASH} to ${jStr(st["end"]) ?? DASH}`;
      const end = jStr(st["end"]);
      const knownAtMs = end === null ? null : Date.parse(`${end}T23:59:59Z`);
      const explain = note("Price index of raw closes on sessions common to every member, base 100. Equal and inverse-volatility weights reset on each rebalance; price weighting holds one share of each. Dividends are not included.");
      if (view === "members") {
        const columns: Column<Row>[] = [
          { id: "key", header: "Member", value: (r) => names.get(str(r["key"]) ?? "") ?? str(r["key"]) },
          { id: "target", header: "Target", align: "right", value: (r) => num(r["target"]), render: (r) => span(shareOf(num(r["target"]))) },
          { id: "current", header: "Current", align: "right", value: (r) => num(r["current"]), render: (r) => span(shareOf(num(r["current"]))) },
          { id: "ret", header: "Return", align: "right", value: (r) => num(r["total_return"]), render: (r) => span(pctOf(num(r["total_return"]))), tone: (r) => toneOf(num(r["total_return"])) },
        ];
        const t = DataTable<Row>({ columns, rows: mb?.rows ?? [], rowKey: (r) => str(r["key"]) ?? "", size: "xs" });
        el.append(kv.el, block("Members", t.el), explain, rawNote(st));
        return { teardown: () => (t.destroy(), kv.destroy()), detail, knownAtMs };
      }
      const drawn = chartDrawn(
        el,
        [
          { spec: { id: "level", title: "Index", token: "accent", width: 2, pane: 0 }, points: line(lv.rows, "level") },
          { spec: { id: "dd", title: "Drawdown", token: "down", pane: 1, percent: true }, points: line(lv.rows, "drawdown", 100) },
        ],
        [kv.el, explain, rawNote(st)],
        detail,
        knownAtMs,
      );
      return { ...drawn, teardown: () => (drawn.teardown(), kv.destroy()) };
    },
  });
}
