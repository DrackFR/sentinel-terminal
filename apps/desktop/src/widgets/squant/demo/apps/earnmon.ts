// `.EARNMON` Earnings Season Factor Monitor demo generator (SPEC-0016 §4.13 vii): 60 demo equities
// reporting in one season. EPS surprise (%) and the 3-day post-report return (reaction, partly
// explained by the surprise and the momentum score), market cap and factor scores per name.
import { buildArrow, date, dayMs, f64, utf8 } from "../arrow";
import { mulberry32, normal, round, uniform } from "../prng";
import { SECTORS, demoEquities } from "../universe";
import { median, seedOf } from "./series";
import { EARNMON_SPEC } from "./specs";
import { type DemoAppDef, type DemoOutput, param, shortHash } from "./types";

/** Reporting window (first and last report date) per season. */
const SEASONS: Readonly<Record<string, readonly [string, number]>> = { "2026Q3": ["2026-10-13", 38], "2026Q2": ["2026-07-14", 37], "2026Q1": ["2026-04-13", 37] };

export const EARNMON_APP: DemoAppDef = {
  spec: EARNMON_SPEC,
  version: "1.0.0",
  origin: "builtin",
  appIndex: 7,
  templateId: "earnings-monitor",
  generate(params, ctx) {
    const eq = demoEquities(60, 8);
    const season = param(params, "season", "2026Q3");
    const [first, span] = SEASONS[season] ?? SEASONS["2026Q3"] ?? ["2026-10-13", 38];
    const rng = mulberry32(ctx.seed + (seedOf(season) % 10_000));
    const mcap = eq.map(() => round(Math.exp(normal(rng, 3.2, 1.0)), 1));
    const scores = eq.map(() => [uniform(rng, 5, 98), uniform(rng, 5, 98), uniform(rng, 5, 98)].map((v) => round(v, 0)));
    const surprise = eq.map(() => round(normal(rng, 0.025, 0.07) + (rng() < 0.08 ? normal(rng, 0, 0.25) : 0), 4));
    const reaction = eq.map((_, i) => round(0.25 * ((surprise[i] ?? 0) - 0.02) + 0.0003 * ((scores[i]?.[2] ?? 50) - 50) + normal(rng, -0.002, 0.032), 4));
    // Report dates: weekdays spread over the window, clustered in the middle weeks.
    const reportDate = eq.map(() => {
      let d = Math.round(Math.max(0, Math.min(span, normal(rng, span / 2, span / 4))));
      let t = dayMs(first) + d * 86_400_000;
      while (new Date(t).getUTCDay() === 0 || new Date(t).getUTCDay() === 6) {
        d += 1;
        t += 86_400_000;
      }
      return t;
    });
    const order = eq.map((_, i) => i).sort((a, b) => (reportDate[b] ?? 0) - (reportDate[a] ?? 0) || a - b);

    const qh = shortHash(`EARNMON|${season}`);
    const meta = { asOf: ctx.asOf, queryHash: qh };
    const bubble = buildArrow(
      {
        figi: utf8(eq.map((e) => e.figi)),
        security: utf8(eq.map((e) => e.name)),
        surprise: f64(surprise),
        reaction: f64(reaction),
        mcap: f64(mcap),
        sector: utf8(eq.map((e) => e.sector)),
      },
      { ...meta, key: "figi", render: { x: "surprise", y: "reaction", size: "mcap", color: "sector", label: "security", xLabel: "EPS surprise", yLabel: "Post-report return", format: "pct" } },
    );
    const reporters = buildArrow(
      {
        figi: utf8(order.map((i) => eq[i]?.figi ?? "")),
        security: utf8(order.map((i) => eq[i]?.name ?? "")),
        sector: utf8(order.map((i) => eq[i]?.sector ?? "")),
        report_date: date(order.map((i) => reportDate[i] ?? 0)),
        surprise: f64(order.map((i) => surprise[i] ?? null)),
        reaction: f64(order.map((i) => reaction[i] ?? null)),
        value: f64(order.map((i) => scores[i]?.[0] ?? null)),
        quality: f64(order.map((i) => scores[i]?.[1] ?? null)),
        momentum: f64(order.map((i) => scores[i]?.[2] ?? null)),
      },
      {
        ...meta,
        key: "figi",
        render: {
          size: "xs",
          columns: {
            figi: { hidden: true },
            report_date: { label: "Reported", format: "date" },
            surprise: { label: "Surprise", format: "pct1" },
            reaction: { label: "Reaction", format: "pct1" },
            value: { label: "Value", format: "num0" },
            quality: { label: "Quality", format: "num0" },
            momentum: { label: "Momentum", format: "num0" },
          },
          heat: { columns: ["reaction"], scale: "diverging", range: 0.08 },
        },
      },
    );
    const sectors = SECTORS.slice(0, 8);
    const bySector = buildArrow(
      { category: utf8([...sectors]), median_reaction: f64(sectors.map((s) => round(median(reaction.filter((_, i) => eq[i]?.sector === s)), 4))) },
      { ...meta, render: { signed: true, format: "pct", series: [{ column: "median_reaction", label: "Median reaction" }] } },
    );
    const outputs: DemoOutput[] = [
      { id: "bubble", kind: "Scatter", rows: eq.length, arrow: bubble },
      { id: "reporters", kind: "Table", rows: eq.length, arrow: reporters },
      { id: "by_sector", kind: "Bar", rows: sectors.length, arrow: bySector },
    ];
    return { outputs };
  },
};
