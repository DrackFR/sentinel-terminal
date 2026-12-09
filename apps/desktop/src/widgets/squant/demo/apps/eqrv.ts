// `.EQRV` Equity Relative Value demo generator (SPEC-0016 §4.13 iv): 50 demo equities × 10 years
// of monthly valuation multiples (log-OU around a sector level). For the chosen metric: today's
// value, own `history_years` mean and z-score, sector median and z-score within the sector.
import { buildArrow, date, f64, monthEnds, utf8 } from "../arrow";
import { mulberry32, normal, round } from "../prng";
import { DEMO_AS_OF_DATE, SECTORS, demoEquities } from "../universe";
import { mean, median, seedOf, std, zscoresBy } from "./series";
import { EQRV_SPEC } from "./specs";
import { type DemoAppDef, type DemoOutput, param, shortHash } from "./types";

const LEVELS: Readonly<Record<string, readonly [number, number]>> = { "P/E": [11, 28], "P/B": [1.1, 4.8], "EV/EBITDA": [6, 16] };
const MONTHS = 120;

export const EQRV_APP: DemoAppDef = {
  spec: EQRV_SPEC,
  version: "1.0.0",
  origin: "builtin",
  appIndex: 4,
  templateId: "equity-relative-value",
  generate(params, ctx) {
    const eq = demoEquities(50, 8);
    const metric = param(params, "metric", "P/E");
    const years = Math.max(1, Math.min(10, Math.round(param(params, "history_years", 5))));
    const [lo, hi] = LEVELS[metric] ?? [11, 28];
    const rng = mulberry32(ctx.seed + (seedOf(metric) % 10_000));
    const months = monthEnds(DEMO_AS_OF_DATE, MONTHS);
    const sectorLevel = SECTORS.map(() => lo + (hi - lo) * rng());
    // Market-wide re-rating cycle shared by every name.
    const cycle = months.map((_, t) => 0.12 * Math.sin((t / MONTHS) * Math.PI * 2 * 2.4 + 0.76));
    const paths = eq.map((_, i) => {
      const lvl = Math.log((sectorLevel[i % 8] ?? lo) * Math.exp(normal(rng, 0, 0.18)));
      let x = lvl + normal(rng, 0, 0.15);
      return months.map((__, t) => {
        x = x + 0.08 * (lvl - x) + normal(rng, 0, 0.055);
        return round(Math.exp(x + (cycle[t] ?? 0)), 2);
      });
    });
    const window = years * 12;
    const current = paths.map((p) => p[MONTHS - 1] ?? 0);
    const ownMean = paths.map((p) => round(mean(p.slice(MONTHS - window)), 2));
    const ownStd = paths.map((p) => std(p.slice(MONTHS - window)));
    const zOwn = current.map((v, i) => round((v - (ownMean[i] ?? v)) / ((ownStd[i] ?? 1) || 1), 2));
    const sectors = eq.map((e) => e.sector);
    const sectorMedian = new Map(SECTORS.map((s) => [s as string, round(median(current.filter((_, i) => sectors[i] === s)), 2)]));
    const zSector = zscoresBy(current, sectors).map((v) => round(v, 2));

    const qh = shortHash(`EQRV|${metric}|${years}`);
    const meta = { asOf: ctx.asOf, queryHash: qh };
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
        ...meta,
        key: "figi",
        render: {
          size: "xs",
          columns: {
            figi: { hidden: true },
            metric: { label: metric, format: "num2" },
            own_mean: { label: `${years}y mean`, format: "num2" },
            z_own: { label: "Z own", format: "signed" },
            sector_median: { label: "Sector median", format: "num2" },
            z_sector: { label: "Z sector", format: "signed" },
          },
          heat: { columns: ["z_own", "z_sector"], scale: "diverging", range: 2.5 },
        },
      },
    );
    const wanted = param(params, "security", "");
    const si = Math.max(0, eq.findIndex((e) => e.figi === wanted));
    const me = eq[si];
    const span = months.slice(MONTHS - window);
    const path = (paths[si] ?? []).slice(MONTHS - window);
    const m = ownMean[si] ?? 0;
    const sd = ownStd[si] ?? 0;
    const peers = eq.flatMap((e, i) => (e.sector === me?.sector ? [i] : []));
    const secMed = span.map((_, k) => round(median(peers.map((i) => paths[i]?.[MONTHS - window + k] ?? Number.NaN)), 2));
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
        ...meta,
        render: {
          format: "num2",
          series: [
            { column: "metric", label: `${me?.name ?? ""} ${metric}`, type: "line" },
            { column: "own_mean", label: `${years}y mean`, type: "line", color: "text-muted", dashed: true },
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
