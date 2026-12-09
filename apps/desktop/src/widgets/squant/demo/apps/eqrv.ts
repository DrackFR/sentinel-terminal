// `.EQRV` Equity Relative Value demo generator (SPEC-0016 §4.13 iv): 50 demo equities × up to 10
// years of monthly valuation multiples (log-OU around a sector level). For the chosen metric:
// today's value, own `history_years` mean and z-score, sector median and z-score within the sector.
// Point in time (Rule D3): every path is generated on a fixed calendar from Jan 2000 with its own
// seeded stream and cut at the last month end visible at `as_of` (midnight rule), so a past `as_of`
// sees exactly the values a later run shows for those months and nothing after. Z-scores are shown
// as neutral (accent) bars around zero, labelled cheap ← → rich: cheap is not "down".
import { buildArrow, date, f64, utf8 } from "../arrow";
import { mulberry32, normal, round } from "../prng";
import { SECTORS, demoEquities } from "../universe";
import { monthIndex, visibleMonthEnds } from "./calendar";
import { emptyRun, queryHash, runMeta, sub } from "./meta";
import { mean, median, seedOf, std, zscoresBy } from "./series";
import { EQRV_SPEC } from "./specs";
import { type DemoAppDef, type DemoOutput, param } from "./types";

const LEVELS: Readonly<Record<string, readonly [number, number]>> = { "P/E": [11, 28], "P/B": [1.1, 4.8], "EV/EBITDA": [6, 16] };
const MONTHS = 120;
const ORIGIN = Date.UTC(2000, 0, 1);
/** Z columns: neutral diverging bars (no market colours), ±2.5σ full scale. */
const Z_BAR = { diverging: true, min: -2.5, max: 2.5 } as const;
/** Legend of the z columns (cheap = below its own history or its sector). */
export const EQRV_Z_LEGEND = "z: cheap ← → rich";

export const EQRV_APP: DemoAppDef = {
  spec: EQRV_SPEC,
  version: "1.0.0",
  origin: "builtin",
  appIndex: 4,
  templateId: "equity-relative-value",
  generate(params, ctx) {
    const eq = demoEquities(50, 8);
    const metric = param(params, "metric", "P/E");
    const [lo, hi] = LEVELS[metric] ?? [11, 28];
    const mseed = ctx.seed + (seedOf(metric) % 10_000);
    const rng = mulberry32(mseed);
    const all = visibleMonthEnds(ORIGIN, ctx.asOf);
    const months = all.slice(-MONTHS);
    const nm = months.length;
    const years0 = Math.round(param(params, "history_years", 5));
    const qh = queryHash("EQRV", ctx.asOf, [metric, years0]);
    if (nm < 2) return emptyRun(EQRV_SPEC, runMeta(ctx.asOf, qh), "no month end of the valuation history is visible at this as_of");
    const first = all.length - nm;
    const t0 = monthIndex(Date.UTC(2016, 11, 31));
    const sectorLevel = SECTORS.map(() => lo + (hi - lo) * rng());
    // Market-wide re-rating cycle shared by every name (anchored to the calendar, not the window).
    const cycle = (k: number): number => 0.12 * Math.sin(((monthIndex(all[k] ?? 0) - t0) / MONTHS) * Math.PI * 2 * 2.4 + 0.76);
    const paths = eq.map((_, i) => {
      const r = mulberry32(mseed + 104_729 * (i + 1));
      const lvl = Math.log((sectorLevel[i % 8] ?? lo) * Math.exp(normal(r, 0, 0.18)));
      let x = lvl + normal(r, 0, 0.15);
      const out: number[] = [];
      all.forEach((__, k) => {
        x = x + 0.08 * (lvl - x) + normal(r, 0, 0.055);
        if (k >= first) out.push(round(Math.exp(x + cycle(k)), 2));
      });
      return out;
    });
    const years = Math.max(1, Math.min(Math.floor(nm / 12) || 1, years0));
    const window = Math.min(nm, years * 12);
    const current = paths.map((p) => p[nm - 1] ?? 0);
    const ownMean = paths.map((p) => round(mean(p.slice(nm - window)), 2));
    const ownStd = paths.map((p) => std(p.slice(nm - window)));
    const zOwn = current.map((v, i) => round((v - (ownMean[i] ?? v)) / ((ownStd[i] ?? 1) || 1), 2));
    const sectors = eq.map((e) => e.sector);
    const sectorMedian = new Map(SECTORS.map((s) => [s as string, round(median(current.filter((_, i) => sectors[i] === s)), 2)]));
    const zSector = zscoresBy(current, sectors).map((v) => round(v, 2));
    const lastMonth = months[nm - 1] !== undefined ? new Date(months[nm - 1] as number).toISOString().slice(0, 10) : "";

    const wanted = param(params, "security", "");
    const found = eq.findIndex((e) => e.figi === wanted);
    const si = Math.max(0, found);
    const me = eq[si];
    const meta = runMeta(ctx.asOf, qh, found >= 0 ? undefined : { security: me?.figi ?? "" });
    const members = buildArrow(
      {
        figi: utf8(eq.map((e) => e.figi)),
        security: utf8(eq.map((e) => e.name)),
        sector: utf8(sectors),
        metric: f64(current),
        own_mean: f64(ownMean),
        z_own: f64(zOwn),
        sector_median: f64(sectors.map((s) => sectorMedian.get(s) ?? null)),
        z_sector: f64(zSector),
      },
      {
        ...sub(meta, `${metric} at ${lastMonth} · z vs own ${years}y history and vs sector · ${EQRV_Z_LEGEND}`),
        key: "figi",
        render: {
          size: "xs",
          selected: me?.figi ?? "",
          columns: {
            figi: { hidden: true },
            metric: { label: metric, format: "num2" },
            own_mean: { label: `${years}y mean`, format: "num2" },
            z_own: { label: "Z own", format: "signed", bar: Z_BAR, width: "minmax(0, 1.2fr)" },
            sector_median: { label: "Sector median", format: "num2" },
            z_sector: { label: "Z sector", format: "signed", bar: Z_BAR, width: "minmax(0, 1.2fr)" },
          },
        },
      },
    );
    const span = months.slice(nm - window);
    const path = (paths[si] ?? []).slice(nm - window);
    const m = ownMean[si] ?? 0;
    const sd = ownStd[si] ?? 0;
    const peers = eq.flatMap((e, i) => (e.sector === me?.sector ? [i] : []));
    const secMed = span.map((_, k) => round(median(peers.map((i) => paths[i]?.[nm - window + k] ?? Number.NaN)), 2));
    const history = buildArrow(
      {
        time: date(span),
        metric: f64(path),
        own_mean: f64(span.map(() => m)),
        upper: f64(span.map(() => round(m + sd, 2))),
        lower: f64(span.map(() => round(m - sd, 2))),
        sector_median: f64(secMed),
      },
      {
        ...sub(meta, `${me?.name ?? ""} · ${metric}, × · month end, ${years}y · z own ${(zOwn[si] ?? 0) > 0 ? "+" : ""}${(zOwn[si] ?? 0).toFixed(2)}`),
        render: {
          format: "num2",
          series: [
            { column: "metric", label: `${me?.name ?? ""} ${metric}`, type: "line", color: "series-1" },
            { column: "own_mean", label: `${years}y mean`, type: "line", color: "text-muted", dash: "dashed" },
            { column: "upper", lower: "lower", label: "±1σ", type: "band", color: "text-muted" },
            { column: "sector_median", label: `${me?.sector ?? "Sector"} median`, type: "line", color: "series-3" },
          ],
        },
      },
    );
    const outputs: DemoOutput[] = [
      { id: "members", kind: "Table", rows: eq.length, arrow: members },
      { id: "history", kind: "TimeSeries", rows: span.length, arrow: history },
    ];
    return { outputs };
  },
};
