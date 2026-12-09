// `.OSCBT` Oscillator Backtest demo generator (SPEC-0016 §4.13 ii): 40 demo equities × 6 sectors
// on synthetic GBM paths (one common market factor). Williams %R rule: enter when %R crosses up
// through `entry_level`, exit when it crosses down through `exit_level` or the trailing stop hits.
// Metrics per security and per sector; KDE (Gaussian, Scott bandwidth) of total / max / min return.
// Point in time (Rule D3): prices run day by day on a fixed weekday calendar from Jan 2015 (own
// seeded streams), cut at the last weekday visible at `as_of` (midnight rule); the `start`…`end`
// window is a slice of that history and never moves with the as_of.
import { buildArrow, date, f64, utf8 } from "../arrow";
import { mulberry32, normal, round, uniform } from "../prng";
import { DEMO_INDEX, SECTORS, demoEquities } from "../universe";
import { dateWindow, visibleWeekdays } from "./calendar";
import { emptyRun, queryHash, runMeta, sub } from "./meta";
import { gbmPath, isoDate, kde, linspace, mean, median, quantile, std } from "./series";
import { OSCBT_SPEC } from "./specs";
import { type DemoAppDef, type DemoOutput, param } from "./types";

export interface BacktestMetrics {
  readonly initial_value: number;
  readonly ending_value: number;
  readonly max_value: number;
  readonly min_value: number;
  readonly max_return: number;
  readonly min_return: number;
  readonly annual_mean: number;
  readonly annual_vol: number;
  readonly sharpe: number;
  readonly trades: number;
  readonly total_return: number;
}
export const METRIC_COLUMNS: readonly (keyof BacktestMetrics)[] = [
  "initial_value",
  "ending_value",
  "max_value",
  "min_value",
  "max_return",
  "min_return",
  "annual_mean",
  "annual_vol",
  "sharpe",
  "trades",
  "total_return",
];
const METRIC_RENDER = {
  initial_value: { label: "Initial", format: "num2" },
  ending_value: { label: "Ending", format: "num2" },
  max_value: { label: "Max value", format: "num2" },
  min_value: { label: "Min value", format: "num2" },
  max_return: { label: "Max return", format: "spct", tone: "signed" },
  min_return: { label: "Min return", format: "spct", tone: "signed" },
  annual_mean: { label: "Ann. mean", format: "spct", tone: "signed" },
  annual_vol: { label: "Ann. vol", format: "pct" },
  sharpe: { label: "Sharpe", format: "signed", tone: "signed" },
  trades: { label: "Trades", format: "num0" },
  total_return: { label: "Total return", format: "spct", tone: "signed", bar: { diverging: true, max: 1 }, width: "minmax(0, 1.6fr)" },
} as const;
/** One colour and line pattern per return measure, shared by the KDE and the sector bars. */
const MEASURES = [
  { column: "total", label: "Total return", color: "series-1" },
  { column: "max", label: "Max return", color: "series-2" },
  { column: "min", label: "Min return", color: "series-3" },
] as const;
const pctText = (v: number): string => `${v > 0 ? "+" : v < 0 ? "−" : ""}${Math.abs(v * 100).toFixed(1)}%`;

const INITIAL = 1000;
/** Fixed origin of every price path; daily step. */
const ORIGIN = Date.UTC(2015, 0, 1);
const DT = 1 / 252;

/**
 * Overflow notes of a clipped density view, one per series and edge: the number of that series'
 * values outside the view and its own extreme, e.g. "Max return 3 above, to +240.0%".
 */
export function overflowNotes(series: readonly { readonly label: string; readonly values: readonly number[] }[], view: readonly [number, number]): { left: string; right: string } {
  const left: string[] = [];
  const right: string[] = [];
  for (const s of series) {
    const below = s.values.filter((v) => v < view[0]);
    const above = s.values.filter((v) => v > view[1]);
    if (below.length > 0) left.push(`${s.label} ${below.length} below, to ${pctText(Math.min(...below))}`);
    if (above.length > 0) right.push(`${s.label} ${above.length} above, to ${pctText(Math.max(...above))}`);
  }
  return { left: left.join(" · "), right: right.join(" · ") };
}

/** Williams %R over `n` bars (NaN until the window is full). */
export function williamsR(high: readonly number[], low: readonly number[], close: readonly number[], n: number): number[] {
  return close.map((c, i) => {
    if (i < n - 1) return Number.NaN;
    let hh = Number.NEGATIVE_INFINITY;
    let ll = Number.POSITIVE_INFINITY;
    for (let k = i - n + 1; k <= i; k += 1) {
      hh = Math.max(hh, high[k] ?? c);
      ll = Math.min(ll, low[k] ?? c);
    }
    return hh > ll ? ((hh - c) / (hh - ll)) * -100 : -50;
  });
}

interface RunResult {
  readonly equity: number[];
  readonly signals: string[];
  readonly metrics: BacktestMetrics;
}

function backtest(close: readonly number[], wr: readonly number[], entry: number, exit: number, stopPct: number, periodsPerYear: number, prevBefore = Number.NaN): RunResult {
  let cash = INITIAL;
  let shares = 0;
  let peak = 0;
  let trades = 0;
  const equity: number[] = [];
  const signals: string[] = [];
  for (let i = 0; i < close.length; i += 1) {
    const c = close[i] ?? 0;
    const prev = i === 0 ? prevBefore : (wr[i - 1] ?? Number.NaN);
    const cur = wr[i] ?? Number.NaN;
    let sig = "";
    if (shares === 0 && Number.isFinite(prev) && prev < entry && cur >= entry) {
      shares = cash / c;
      cash = 0;
      peak = c;
      trades += 1;
      sig = "entry";
    } else if (shares > 0) {
      peak = Math.max(peak, c);
      const stopped = stopPct > 0 && c <= peak * (1 - stopPct / 100);
      const crossed = Number.isFinite(prev) && prev > exit && cur <= exit;
      if (stopped || crossed) {
        cash = shares * c;
        shares = 0;
        sig = "exit";
      }
    }
    equity.push(round(cash + shares * c, 2));
    signals.push(sig);
  }
  const rets = equity.slice(1).map((v, i) => v / (equity[i] ?? v) - 1);
  const am = mean(rets) * periodsPerYear;
  const av = std(rets) * Math.sqrt(periodsPerYear);
  const maxV = Math.max(...equity);
  const minV = Math.min(...equity);
  const end = equity[equity.length - 1] ?? INITIAL;
  return {
    equity,
    signals,
    metrics: {
      initial_value: INITIAL,
      ending_value: round(end, 2),
      max_value: round(maxV, 2),
      min_value: round(minV, 2),
      max_return: round(maxV / INITIAL - 1, 4),
      min_return: round(minV / INITIAL - 1, 4),
      annual_mean: round(Number.isFinite(am) ? am : 0, 4),
      annual_vol: round(Number.isFinite(av) ? av : 0, 4),
      sharpe: round(av > 0 ? am / av : 0, 2),
      trades,
      total_return: round(end / INITIAL - 1, 4),
    },
  };
}

export const OSCBT_APP: DemoAppDef = {
  spec: OSCBT_SPEC,
  version: "1.0.0",
  origin: "builtin",
  appIndex: 2,
  templateId: "oscillator-backtest",
  generate(params, ctx) {
    const eq = demoEquities(40, 6);
    const startIso = param(params, "start", "2021-12-07");
    const endIso = param(params, "end", "2026-12-07");
    const weekly = param(params, "periodicity", "weekly") === "weekly";
    const period = Math.max(2, Math.round(param(params, "period", 14)));
    const entry = param(params, "entry_level", -80);
    const exit = param(params, "exit_level", -20);
    const stop = param(params, "trailing_stop_pct", 10);
    const qh = queryHash("OSCBT", ctx.asOf, [startIso, endIso, weekly, period, entry, exit, stop]);
    const ppy = weekly ? 52 : 252;

    // Fixed daily calendar from ORIGIN cut at the last weekday visible at as_of (midnight rule).
    // Market factor, benchmark and every security path are drawn day by day from their own
    // streams, so a price at a date never depends on the as_of, the window or the periodicity.
    const daily = visibleWeekdays(ORIGIN, ctx.asOf);
    const N = daily.length;
    // One stream per path and per use (each draws once per day in calendar order), so a longer
    // calendar only appends draws and never shifts the earlier ones.
    const frng = mulberry32(ctx.seed);
    const factor = Array.from({ length: N }, () => normal(frng));
    const benchDaily = gbmPath(mulberry32(ctx.seed + 1), N, { s0: 100, mu: 0.07, sigma: 0.16, dt: DT, factor, beta: 1.65 });
    const paths = eq.map((_, i) => {
      const r = mulberry32(ctx.seed + 104_729 * (i + 1));
      const sigma = uniform(r, 0.18, 0.42);
      const s0 = uniform(r, 20, 180);
      const mu = normal(r, 0.06, 0.07);
      const beta = uniform(r, 0.6, 1.4);
      const close = gbmPath(r, N, { s0, mu, sigma, dt: DT, factor, beta });
      const rr = mulberry32(ctx.seed + 104_729 * (i + 1) + 7);
      const high: number[] = [];
      const low: number[] = [];
      for (const c of close) {
        high.push(c + c * Math.abs(normal(rr, 0, sigma * Math.sqrt(DT) * 0.6)));
        low.push(c - c * Math.abs(normal(rr, 0, sigma * Math.sqrt(DT) * 0.6)));
      }
      return { close, high, low };
    });
    // Bars of the chosen periodicity over the whole visible history: daily, or Friday-closing
    // weeks (high/low over the week). A week is a bar once its Friday is visible.
    const fridayIdx = daily.flatMap((t, i) => (new Date(t).getUTCDay() === 5 ? [i] : []));
    const barIdx = weekly ? fridayIdx : daily.map((_, i) => i);
    const barTimes = barIdx.map((i) => daily[i] ?? 0);
    const agg = (xs: readonly number[], pick: (a: number, b: number) => number): number[] =>
      barIdx.map((end, k) => {
        const from = k === 0 ? Math.max(0, end - 4) : (barIdx[k - 1] ?? 0) + 1;
        let v = xs[end] ?? Number.NaN;
        for (let j = from; j <= end; j += 1) v = pick(v, xs[j] ?? v);
        return v;
      });
    const win = dateWindow(barTimes, startIso, endIso);
    const times = barTimes.slice(win.from, win.to);
    const n = times.length;
    if (n < 2) return emptyRun(OSCBT_SPEC, runMeta(ctx.asOf, qh), `no ${weekly ? "week" : "day"} of ${startIso} → ${endIso} is visible at this as_of`);
    const start = isoDate(times[0] ?? 0);
    const end = isoDate(times[n - 1] ?? 0);
    const benchBars = barIdx.map((i) => benchDaily[i] ?? 0).slice(win.from, win.to);
    const benchEquity = benchBars.map((p) => round((p / (benchBars[0] ?? 1)) * INITIAL, 2));
    const benchReturn = (benchEquity[n - 1] ?? INITIAL) / INITIAL - 1;

    const runs = paths.map((p) => {
      const close = barIdx.map((i) => p.close[i] ?? 0);
      const high = weekly ? agg(p.high, Math.max) : barIdx.map((i) => p.high[i] ?? 0);
      const low = weekly ? agg(p.low, Math.min) : barIdx.map((i) => p.low[i] ?? 0);
      // %R over the whole history (a bar's %R never depends on the window), then the window.
      const wrAll = williamsR(high, low, close, period);
      const wr = wrAll.slice(win.from, win.to);
      // The rule sees the bar before the window for its first cross.
      const prev = wrAll[win.from - 1] ?? Number.NaN;
      return { wr, ...backtest(close.slice(win.from, win.to), wr, entry, exit, stop, ppy, prev) };
    });

    const wanted = param(params, "security_detail", "");
    const found = eq.findIndex((e) => e.figi === wanted);
    const di = Math.max(0, found);
    const meta = runMeta(ctx.asOf, qh, found >= 0 ? undefined : { security_detail: eq[di]?.figi ?? "" });
    const span = `${start} → ${end} · ${weekly ? "weekly" : "daily"}`;
    const metricCols = (rows: readonly BacktestMetrics[]) => Object.fromEntries(METRIC_COLUMNS.map((c) => [c, f64(rows.map((m) => m[c]))]));

    // ---- main: KDE + sector bars ----
    const total = runs.map((r) => r.metrics.total_return);
    const maxR = runs.map((r) => r.metrics.max_return);
    const minR = runs.map((r) => r.metrics.min_return);
    const all = [...total, ...maxR, ...minR];
    // KDE on a grid over the full sample (so every curve integrates correctly); the view is clipped
    // to the central mass (2.5th–97.5th percentile of the pooled returns) with one overflow note per
    // series and edge: how many of THAT series' values fall outside and its own extreme.
    const lo = Math.min(...all);
    const hi = Math.max(...all);
    const pad = (hi - lo) * 0.04 || 0.1;
    const grid = linspace(lo - pad, hi + pad, 241);
    const cLo = quantile(all, 0.025);
    const cHi = quantile(all, 0.975);
    const cPad = (cHi - cLo) * 0.08;
    const view: [number, number] = [round(cLo - cPad, 4), round(cHi + cPad, 4)];
    const edges = overflowNotes(
      [
        { label: MEASURES[0].label, values: total },
        { label: MEASURES[1].label, values: maxR },
        { label: MEASURES[2].label, values: minR },
      ],
      view,
    );
    const kdeArrow = buildArrow(
      { x: f64(grid.map((g) => round(g, 5))), total: f64(kde(total, grid).map((v) => round(v, 5))), max: f64(kde(maxR, grid).map((v) => round(v, 5))), min: f64(kde(minR, grid).map((v) => round(v, 5))) },
      {
        ...sub(meta, `density of ${eq.length} backtests · ${span}`),
        render: {
          xFormat: "pct",
          xLabel: "Return",
          yLabel: "Density",
          format: "num1",
          xRange: view,
          edges,
          xGuides: [{ value: round(benchReturn, 4), label: `${DEMO_INDEX.name} buy & hold ${pctText(benchReturn)}`, tone: "accent" }],
          series: [
            { ...MEASURES[0], fill: true, note: `median ${pctText(median(total))}` },
            { ...MEASURES[1], dash: "dashed", note: `median ${pctText(median(maxR))}` },
            { ...MEASURES[2], dash: "dotted", note: `median ${pctText(median(minR))}` },
          ],
        },
      },
    );
    const sectors = SECTORS.slice(0, 6);
    const bySector = sectors.map((s) => runs.filter((_, i) => eq[i]?.sector === s));
    const sectorBars = buildArrow(
      {
        category: utf8([...sectors]),
        total: f64(bySector.map((rs) => round(mean(rs.map((r) => r.metrics.total_return)), 4))),
        max: f64(bySector.map((rs) => round(mean(rs.map((r) => r.metrics.max_return)), 4))),
        min: f64(bySector.map((rs) => round(mean(rs.map((r) => r.metrics.min_return)), 4))),
      },
      {
        ...sub(meta, `mean per sector · % return · ${span}`),
        render: {
          format: "spct",
          series: MEASURES,
          guides: [{ value: round(benchReturn, 4), label: `${DEMO_INDEX.name} buy & hold` }],
        },
      },
    );
    // ---- Stock analysis ----
    const stock = buildArrow(
      {
        figi: utf8(eq.map((e) => e.figi)),
        security: utf8(eq.map((e) => e.name)),
        sector: utf8(eq.map((e) => e.sector)),
        ...metricCols(runs.map((r) => r.metrics)),
      },
      { ...sub(meta, `${eq.length} securities · %R(${period}) rule · ${span}`), key: "figi", render: { size: "xs", selected: eq[di]?.figi ?? "", columns: { figi: { hidden: true }, ...METRIC_RENDER } } },
    );
    const detail = runs[di];
    const curve = buildArrow(
      {
        time: date(times),
        equity: f64(detail?.equity ?? []),
        benchmark: f64(benchEquity),
        wr: f64((detail?.wr ?? []).map((v) => (Number.isFinite(v) ? round(v, 2) : null))),
        signal: utf8(detail?.signals ?? []),
      },
      {
        ...sub(meta, `${eq[di]?.name ?? ""} · equity from ${INITIAL.toLocaleString("en-US")} · ${span}`),
        render: {
          series: [
            { column: "equity", label: `${eq[di]?.name ?? ""} strategy`, type: "line" },
            { column: "benchmark", label: DEMO_INDEX.name, type: "line", color: "series-2", dash: "dashed" },
            { column: "wr", label: `%R (${period})`, type: "line", pane: 1, color: "series-4", format: "num0" },
          ],
          markers: { column: "signal" },
          guides: [
            { value: entry, label: "Entry", pane: 1 },
            { value: exit, label: "Exit", pane: 1 },
          ],
        },
      },
    );

    // ---- Sector analysis ----
    const sectorRows: BacktestMetrics[] = bySector.map((rs) => {
      const avg = (k: keyof BacktestMetrics, dp: number): number => round(mean(rs.map((r) => r.metrics[k])), dp);
      return {
        initial_value: INITIAL,
        ending_value: avg("ending_value", 2),
        max_value: avg("max_value", 2),
        min_value: avg("min_value", 2),
        max_return: avg("max_return", 4),
        min_return: avg("min_return", 4),
        annual_mean: avg("annual_mean", 4),
        annual_vol: avg("annual_vol", 4),
        sharpe: avg("sharpe", 2),
        trades: rs.reduce((a, r) => a + r.metrics.trades, 0),
        total_return: avg("total_return", 4),
      };
    });
    const sector = buildArrow(
      { sector: utf8([...sectors]), securities: f64(bySector.map((rs) => rs.length)), ...metricCols(sectorRows) },
      { ...sub(meta, `mean per sector · ${span}`), key: "sector", render: { columns: { securities: { label: "Names", format: "num0" }, ...METRIC_RENDER } } },
    );

    const outputs: DemoOutput[] = [
      { id: "kde", kind: "Line", rows: grid.length, arrow: kdeArrow },
      { id: "sector_vs_bench", kind: "Bar", rows: sectors.length, arrow: sectorBars },
      { id: "stock_metrics", kind: "Table", rows: eq.length, arrow: stock },
      { id: "equity_curve", kind: "TimeSeries", rows: n, arrow: curve },
      { id: "sector_metrics", kind: "Table", rows: sectors.length, arrow: sector },
    ];
    return { outputs, progress: { total: eq.length, message: (done, all2) => `${done}/${all2} completed` } };
  },
};
