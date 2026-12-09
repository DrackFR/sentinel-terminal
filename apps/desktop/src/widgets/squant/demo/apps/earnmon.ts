// `.EARNMON` Earnings Season Factor Monitor demo generator (SPEC-0016 §4.13 vii): 60 demo equities
// reporting in one season. EPS surprise (%) and the 3-day post-report return (reaction, partly
// explained by the surprise and the momentum score), market cap and factor scores per name.
// Point in time (Rule D3, midnight rule): only names whose report day has ended by `as_of` appear,
// and a reaction is shown only once its 3-day window has closed (the 3rd weekday after the report
// has ended). A season with no report visible yet falls back to the latest season that has one
// (reported as the effective `season`); with none at all, every output is empty and says so.
import { META } from "../../shared/wire";
import { DAY_MS, dayVisible } from "../../shared/asof";
import { buildArrow, date, dayMs, f64, utf8 } from "../arrow";
import { mulberry32, normal, round, uniform } from "../prng";
import { SECTORS, demoEquities } from "../universe";
import { asOfMs } from "./calendar";
import { queryHash, runMeta, sub } from "./meta";
import { isoDate, median, seedOf } from "./series";
import { EARNMON_SPEC } from "./specs";
import { type DemoAppDef, type DemoOutput, param } from "./types";

/** Reporting window (first report date, span in days) per season, newest first. */
const SEASONS: Readonly<Record<string, readonly [string, number]>> = { "2026Q3": ["2026-10-13", 38], "2026Q2": ["2026-07-14", 37], "2026Q1": ["2026-04-13", 37] };

interface Season {
  readonly mcap: number[];
  readonly scores: number[][];
  readonly surprise: number[];
  readonly reaction: number[];
  readonly reportDate: number[];
}

/** One season's data: its own seeded stream (never the as_of). */
function seasonData(seed: number, season: string, n: number): Season {
  const [first, span] = SEASONS[season] ?? SEASONS["2026Q3"] ?? ["2026-10-13", 38];
  const rng = mulberry32(seed + (seedOf(season) % 10_000));
  const ids = Array.from({ length: n }, (_, i) => i);
  const mcap = ids.map(() => round(Math.exp(normal(rng, 3.2, 1.0)), 1));
  const scores = ids.map(() => [uniform(rng, 5, 98), uniform(rng, 5, 98), uniform(rng, 5, 98)].map((v) => round(v, 0)));
  const surprise = ids.map(() => round(normal(rng, 0.025, 0.07) + (rng() < 0.08 ? normal(rng, 0, 0.25) : 0), 4));
  const reaction = ids.map((i) => round(0.25 * ((surprise[i] ?? 0) - 0.02) + 0.0003 * ((scores[i]?.[2] ?? 50) - 50) + normal(rng, -0.002, 0.032), 4));
  // Report dates: weekdays spread over the window, clustered in the middle weeks.
  const reportDate = ids.map(() => {
    let d = Math.round(Math.max(0, Math.min(span, normal(rng, span / 2, span / 4))));
    let t = dayMs(first) + d * DAY_MS;
    while (new Date(t).getUTCDay() === 0 || new Date(t).getUTCDay() === 6) {
      d += 1;
      t += DAY_MS;
    }
    return t;
  });
  return { mcap, scores, surprise, reaction, reportDate };
}

/** The 3-day reaction window ends with the 3rd weekday after the report. */
function reactionDay(t: number): number {
  let k = 0;
  let d = t;
  while (k < 3) {
    d += DAY_MS;
    const wd = new Date(d).getUTCDay();
    if (wd !== 0 && wd !== 6) k += 1;
  }
  return d;
}

export const EARNMON_APP: DemoAppDef = {
  spec: EARNMON_SPEC,
  version: "1.0.0",
  origin: "builtin",
  appIndex: 7,
  templateId: "earnings-monitor",
  generate(params, ctx) {
    const eq = demoEquities(60, 8);
    const asked = param<string>(params, "season", "2026Q3");
    const requested = SEASONS[asked] !== undefined ? asked : "2026Q3";
    const limit = asOfMs(ctx.asOf);
    // The requested season, else the latest earlier season with a report visible at as_of.
    const order0 = Object.keys(SEASONS).sort((a, b) => dayMs(SEASONS[b]?.[0] ?? "") - dayMs(SEASONS[a]?.[0] ?? ""));
    const candidates = [requested, ...order0.filter((s) => dayMs(SEASONS[s]?.[0] ?? "") < dayMs(SEASONS[requested]?.[0] ?? ""))];
    let season = requested;
    let data = seasonData(ctx.seed, requested, eq.length);
    for (const s of candidates) {
      const d = s === requested ? data : seasonData(ctx.seed, s, eq.length);
      if (d.reportDate.some((t) => dayVisible(t, limit))) {
        season = s;
        data = d;
        break;
      }
    }
    const { mcap, scores, surprise, reaction, reportDate } = data;
    const reported = eq.map((_, i) => i).filter((i) => dayVisible(reportDate[i] ?? Number.POSITIVE_INFINITY, limit));
    const known = (i: number): boolean => dayVisible(reactionDay(reportDate[i] ?? 0), limit);
    const reactionAt = (i: number): number | null => (known(i) ? (reaction[i] ?? null) : null);
    const order = [...reported].sort((a, b) => (reportDate[b] ?? 0) - (reportDate[a] ?? 0) || a - b);
    // Known at the end of the report day (or of the reaction window's last day).
    const knownTimes = reported.map((i) => (known(i) ? reactionDay(reportDate[i] ?? 0) : (reportDate[i] ?? 0)) + DAY_MS);
    const maxKnown = knownTimes.length > 0 ? { [META.maxKnownAt]: new Date(Math.max(...knownTimes)).toISOString() } : {};

    const qh = queryHash("EARNMON", ctx.asOf, [season]);
    const meta = runMeta(ctx.asOf, qh, season !== asked ? { season } : undefined);
    const scope =
      reported.length > 0
        ? `${season} · ${reported.length} of ${eq.length} reported`
        : `${season} · no company has reported by ${isoDate(limit - DAY_MS)}`;
    const bubble = buildArrow(
      {
        figi: utf8(reported.map((i) => eq[i]?.figi ?? "")),
        security: utf8(reported.map((i) => eq[i]?.name ?? "")),
        surprise: f64(reported.map((i) => surprise[i] ?? null)),
        reaction: f64(reported.map(reactionAt)),
        mcap: f64(reported.map((i) => mcap[i] ?? null)),
        sector: utf8(reported.map((i) => eq[i]?.sector ?? "")),
      },
      {
        ...sub(meta, `EPS surprise vs 3-day reaction · size = market cap · ${scope}`, maxKnown),
        key: "figi",
        render: { x: "surprise", y: "reaction", size: "mcap", color: "sector", label: "security", xLabel: "EPS surprise", yLabel: "Post-report return", format: "pct" },
      },
    );
    const reporters = buildArrow(
      {
        figi: utf8(order.map((i) => eq[i]?.figi ?? "")),
        security: utf8(order.map((i) => eq[i]?.name ?? "")),
        sector: utf8(order.map((i) => eq[i]?.sector ?? "")),
        report_date: date(order.map((i) => reportDate[i] ?? 0)),
        surprise: f64(order.map((i) => surprise[i] ?? null)),
        reaction: f64(order.map(reactionAt)),
        value: f64(order.map((i) => scores[i]?.[0] ?? null)),
        quality: f64(order.map((i) => scores[i]?.[1] ?? null)),
        momentum: f64(order.map((i) => scores[i]?.[2] ?? null)),
      },
      {
        ...sub(meta, `newest first · surprise vs consensus, 3-day reaction · ${scope}`, maxKnown),
        key: "figi",
        render: {
          size: "xs",
          columns: {
            figi: { hidden: true },
            security: { width: "minmax(0, 1.2fr)" },
            report_date: { label: "Reported", format: "date", width: "80px" },
            surprise: { label: "Surprise", format: "spct1", tone: "signed" },
            reaction: { label: "Reaction", format: "spct1", tone: "signed", bar: { diverging: true, max: 0.1 }, width: "minmax(0, 1.5fr)" },
            value: { label: "Value", format: "num0" },
            quality: { label: "Quality", format: "num0" },
            momentum: { label: "Momentum", format: "num0" },
          },
          heat: { columns: ["value", "quality", "momentum"], scale: "diverging", mid: 50, range: 40 },
        },
      },
    );
    // Sectors with at least one closed reaction window (no empty bars, no fake axis).
    const sectorRows = SECTORS.slice(0, 8).flatMap((s) => {
      const xs = order.filter((i) => eq[i]?.sector === s && known(i)).map((i) => reaction[i] ?? Number.NaN);
      return xs.length > 0 ? [{ sector: s, median: round(median(xs), 4) }] : [];
    });
    const bySector = buildArrow(
      { category: utf8(sectorRows.map((r) => r.sector)), median_reaction: f64(sectorRows.map((r) => r.median)) },
      { ...sub(meta, `median 3-day post-report return · ${scope}`, maxKnown), render: { signed: true, format: "spct", yLabel: "Median reaction", series: [{ column: "median_reaction", label: "Median reaction" }] } },
    );
    const outputs: DemoOutput[] = [
      { id: "bubble", kind: "Scatter", rows: reported.length, arrow: bubble },
      { id: "reporters", kind: "Table", rows: order.length, arrow: reporters },
      { id: "by_sector", kind: "Bar", rows: sectorRows.length, arrow: bySector },
    ];
    return { outputs };
  },
};
