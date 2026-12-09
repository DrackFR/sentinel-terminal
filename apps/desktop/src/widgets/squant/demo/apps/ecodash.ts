// `.ECODASH` Economics Dashboard demo generator (SPEC-0016 §4.13 v): 40 countries (real ISO3 codes
// and names) × 10 years of monthly synthetic values per indicator, shaped by a shared global cycle
// (a 2020 shock, a 2021–23 inflation wave and the policy-rate response) around country levels.
// Point in time (Rule D3): each country's series runs on a fixed calendar from Jan 2000 with its own
// seeded stream; a run sees only the releases known at `as_of` (the release day — reference month
// end + release lag — has ended by as_of: the midnight rule), so `known_at` and every date stay
// before the as_of day and past values never change.
import { META } from "../../shared/wire";
import { buildArrow, date, f64, utf8 } from "../arrow";
import { mulberry32, normal, round } from "../prng";
import { DAY, monthIndex, releasedMonthEnds } from "./calendar";
import { emptyRun, queryHash, runMeta, sub } from "./meta";
import { median, seedOf } from "./series";
import { ECODASH_SPEC } from "./specs";
import { type DemoAppDef, type DemoOutput, param } from "./types";

/** ISO3, name, typical GDP growth, CPI inflation, policy rate, unemployment (%). */
export const ECO_COUNTRIES: readonly (readonly [string, string, number, number, number, number])[] = [
  ["USA", "United States", 2.2, 2.9, 4.5, 4.1],
  ["CAN", "Canada", 1.6, 2.4, 3.0, 6.4],
  ["MEX", "Mexico", 1.4, 4.2, 9.5, 2.8],
  ["BRA", "Brazil", 2.1, 4.6, 11.5, 7.6],
  ["ARG", "Argentina", -0.8, 32.0, 35.0, 7.2],
  ["CHL", "Chile", 2.0, 4.1, 5.5, 8.4],
  ["COL", "Colombia", 1.8, 5.6, 9.5, 10.2],
  ["PER", "Peru", 2.6, 2.6, 5.0, 6.6],
  ["GBR", "United Kingdom", 1.0, 3.2, 4.25, 4.6],
  ["DEU", "Germany", 0.4, 2.3, 2.25, 3.3],
  ["FRA", "France", 0.9, 1.8, 2.25, 7.4],
  ["ITA", "Italy", 0.6, 1.6, 2.25, 6.3],
  ["ESP", "Spain", 2.4, 2.8, 2.25, 11.2],
  ["NLD", "Netherlands", 1.3, 3.1, 2.25, 3.7],
  ["SWE", "Sweden", 1.1, 1.9, 2.5, 8.3],
  ["NOR", "Norway", 1.4, 3.0, 4.25, 4.0],
  ["CHE", "Switzerland", 1.2, 0.8, 0.5, 2.6],
  ["POL", "Poland", 3.1, 4.4, 5.25, 2.9],
  ["TUR", "Türkiye", 3.4, 34.0, 40.0, 8.6],
  ["ZAF", "South Africa", 0.9, 4.5, 7.5, 32.1],
  ["NGA", "Nigeria", 3.0, 21.0, 26.0, 5.0],
  ["EGY", "Egypt", 3.8, 18.0, 23.0, 6.6],
  ["KEN", "Kenya", 4.8, 4.6, 10.0, 5.6],
  ["MAR", "Morocco", 3.2, 1.6, 2.5, 13.1],
  ["SAU", "Saudi Arabia", 2.6, 2.1, 5.0, 4.8],
  ["ARE", "United Arab Emirates", 3.9, 2.0, 4.5, 2.3],
  ["ISR", "Israel", 2.4, 3.0, 4.5, 3.1],
  ["IND", "India", 6.6, 3.6, 6.0, 4.9],
  ["CHN", "China", 4.7, 0.4, 3.0, 5.1],
  ["JPN", "Japan", 0.8, 2.6, 0.75, 2.5],
  ["KOR", "South Korea", 1.9, 2.0, 2.5, 2.8],
  ["IDN", "Indonesia", 5.0, 2.2, 5.0, 4.9],
  ["THA", "Thailand", 2.4, 0.6, 1.75, 1.0],
  ["VNM", "Vietnam", 6.8, 3.4, 4.5, 2.2],
  ["PHL", "Philippines", 5.6, 2.4, 5.25, 4.0],
  ["MYS", "Malaysia", 4.6, 1.6, 2.75, 3.1],
  ["AUS", "Australia", 1.9, 2.8, 3.6, 4.2],
  ["NZL", "New Zealand", 1.0, 2.7, 3.0, 5.3],
  ["PAK", "Pakistan", 2.8, 6.0, 11.0, 8.0],
  ["FIN", "Finland", 0.7, 1.7, 2.25, 9.6],
];

const INDICATORS = ["GDP growth", "CPI inflation", "Policy rate", "Unemployment"] as const;
type Indicator = (typeof INDICATORS)[number];
/** Release lag after the reference month end (days) per indicator. */
const LAG: Readonly<Record<Indicator, number>> = { "GDP growth": 30, "CPI inflation": 14, "Policy rate": 3, Unemployment: 24 };
const MONTHS = 120;
const ORIGIN = Date.UTC(2000, 0, 1);
/** Calendar month number of Nov 2016 (t = 0 of the global cycle). */
const T0 = monthIndex(Date.UTC(2016, 10, 30));

/** Global cycle value at month t (0 = Nov 2016) for an indicator. */
function cycle(ind: Indicator, t: number): number {
  const covid = t >= 39 && t <= 44 ? [-7, -11, -6, -3, -1.5, -0.5][t - 39] ?? 0 : t >= 51 && t <= 56 ? [5, 7, 4, 2.5, 1.5, 0.5][t - 51] ?? 0 : 0;
  const infl = Math.max(0, 1 - Math.abs(t - 70) / 20);
  switch (ind) {
    case "GDP growth":
      return covid;
    case "CPI inflation":
      return 5.5 * infl - (t >= 39 && t <= 46 ? 0.8 : 0);
    case "Policy rate":
      return 3.6 * Math.max(0, Math.min(1, (t - 64) / 12)) * (t > 96 ? Math.max(0.3, 1 - (t - 96) / 40) : 1) - (t >= 40 && t < 64 ? 1 : 0);
    case "Unemployment":
      return t >= 40 && t <= 52 ? 3.2 * Math.max(0, 1 - (t - 40) / 12) : 0;
  }
}

export const ECODASH_APP: DemoAppDef = {
  spec: ECODASH_SPEC,
  version: "1.0.0",
  origin: "builtin",
  appIndex: 5,
  templateId: "economics-dashboard",
  generate(params, ctx) {
    const raw = param(params, "indicator", "CPI inflation");
    const ind: Indicator = (INDICATORS as readonly string[]).includes(raw) ? (raw as Indicator) : "CPI inflation";
    const k = INDICATORS.indexOf(ind);
    const iseed = ctx.seed + (seedOf(ind) % 10_000);
    // Reference months whose release day has ended at as_of for every country (lag + up to 4 days).
    const all = releasedMonthEnds(ORIGIN, LAG[ind] + 4, ctx.asOf);
    const months = all.slice(-MONTHS);
    const nm = months.length;
    const qh = queryHash("ECODASH", ctx.asOf, [ind]);
    if (nm < 2) return emptyRun(ECODASH_SPEC, runMeta(ctx.asOf, qh), `no ${ind} release is known at this as_of`);
    const first = all.length - nm;
    const series = ECO_COUNTRIES.map((c, ci) => {
      const rng = mulberry32(iseed + 7_919 * (ci + 1));
      const base = Number(c[2 + k] ?? 0);
      const sens = ind === "CPI inflation" ? 0.4 + base / 8 : ind === "Policy rate" ? 0.5 + Math.min(1.5, base / 6) : 0.6 + rng() * 0.8;
      let e = 0;
      const out: number[] = [];
      all.forEach((m, j) => {
        const t = monthIndex(m) - T0;
        e = e * 0.85 + normal(rng, 0, ind === "Policy rate" ? 0.08 : ind === "GDP growth" ? 0.45 : 0.18 * (1 + base / 20));
        const v = base + sens * cycle(ind, t) + e;
        if (j < first) return;
        if (ind === "Policy rate") out.push(Math.max(0, Math.round(v * 4) / 4));
        else if (ind === "Unemployment") out.push(round(Math.max(0.5, v), 1));
        else out.push(round(v, 1));
      });
      return out;
    });
    const lastObs = months[nm - 1] ?? 0;
    const latest = series.map((s) => s[nm - 1] ?? 0);
    const previous = series.map((s) => s[nm - 2] ?? 0);
    const knownAt = ECO_COUNTRIES.map((_, i) => lastObs + (LAG[ind] + (i % 5)) * DAY);
    const maxKnown = new Date(Math.max(...knownAt)).toISOString();
    const refMonth = new Date(lastObs).toISOString().slice(0, 7);

    const wantedIso = param(params, "country", "BRA").toUpperCase();
    const found = ECO_COUNTRIES.findIndex((c) => c[0] === wantedIso);
    const ci = found >= 0 ? found : Math.max(0, ECO_COUNTRIES.findIndex((c) => c[0] === "BRA"));
    const me = ECO_COUNTRIES[ci];
    const meta = runMeta(ctx.asOf, qh, found >= 0 ? undefined : { country: me?.[0] ?? "" });
    const known = { [META.maxKnownAt]: maxKnown };
    const order = ECO_COUNTRIES.map((_, i) => i).sort((a, b) => (ECO_COUNTRIES[a]?.[1] ?? "").localeCompare(ECO_COUNTRIES[b]?.[1] ?? ""));
    const fmt = ind === "Policy rate" ? "num2" : "num1";
    const map = buildArrow(
      { iso3: utf8(ECO_COUNTRIES.map((c) => c[0])), value: f64(latest), label: utf8(ECO_COUNTRIES.map((c) => c[1])), known_at: date(knownAt) },
      {
        ...sub(meta, `${ind}, % · reference month ${refMonth} · latest release known at as_of`, known),
        key: "iso3",
        render: { scale: ind === "GDP growth" ? "diverging" : "sequential", unit: "%", format: fmt, legendTitle: `${ind}, %` },
      },
    );
    const med = months.map((_, t) => round(median(series.map((s) => s[t] ?? Number.NaN)), 2));
    const hist = buildArrow(
      { time: date(months), value: f64(series[ci] ?? []), median: f64(med) },
      {
        ...sub(meta, `${me?.[1] ?? ""} · ${ind}, % · monthly to ${refMonth}`, known),
        render: {
          format: fmt,
          series: [
            { column: "value", label: `${me?.[1] ?? ""} · ${ind} (%)`, type: "area", color: "series-1" },
            { column: "median", label: "Median of 40 countries", type: "line", color: "text-muted", dash: "dashed" },
          ],
        },
      },
    );
    const table = buildArrow(
      {
        iso3: utf8(order.map((i) => ECO_COUNTRIES[i]?.[0] ?? "")),
        country: utf8(order.map((i) => ECO_COUNTRIES[i]?.[1] ?? "")),
        latest: f64(order.map((i) => latest[i] ?? null)),
        previous: f64(order.map((i) => previous[i] ?? null)),
        change: f64(order.map((i) => round((latest[i] ?? 0) - (previous[i] ?? 0), 2))),
        known_at: date(order.map((i) => knownAt[i] ?? 0)),
      },
      {
        ...sub(meta, `${ind}, % · change vs prior month · ${ECO_COUNTRIES.length} countries`, known),
        key: "iso3",
        render: {
          size: "xs",
          selected: me?.[0] ?? "",
          columns: {
            iso3: { label: "ISO", width: "40px" },
            country: { width: "minmax(0, 1.3fr)" },
            latest: { label: "Latest", format: fmt, bar: ind === "GDP growth" ? { diverging: true } : { max: Math.max(...latest.filter((v) => v < 15), 1) }, width: "minmax(0, 1.4fr)" },
            previous: { label: "Previous", format: fmt },
            change: { label: "Change", format: "signed", tone: "signed" },
            // Wide enough for a full date at 1920 px; the cell title carries the full instant.
            known_at: { label: "Known at", format: "date", width: "96px" },
          },
        },
      },
    );
    const outputs: DemoOutput[] = [
      { id: "map", kind: "Choropleth", rows: ECO_COUNTRIES.length, arrow: map },
      { id: "series", kind: "TimeSeries", rows: nm, arrow: hist },
      { id: "table", kind: "Table", rows: ECO_COUNTRIES.length, arrow: table },
    ];
    return { outputs };
  },
};
