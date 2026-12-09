// `VOLARB` fixture user app (origin "local"): one output of each core kind (Kpi, Table,
// TimeSeries, Text) for the dot-app host tests and the `WIDGETS` gallery. Point in time (Rule D3):
// the spread runs day by day on a fixed weekday calendar from 2026-06-01, seeded by the security
// only, and is cut at the last weekday visible at `as_of` (midnight rule).
import { buildArrow, date, f64, utf8 } from "../arrow";
import { mulberry32, normal, round } from "../prng";
import { visibleWeekdays } from "./calendar";
import { queryHash, runMeta } from "./meta";
import { seedOf } from "./series";
import { VOLARB_SPEC } from "./specs";
import { type DemoAppDef, type DemoOutput, param } from "./types";

/** Fixed origin of the spread history. */
const ORIGIN = Date.UTC(2026, 5, 1);

const TENORS = ["1M", "2M", "3M", "6M", "9M", "12M"];

export const VOLARB_APP: DemoAppDef = {
  spec: VOLARB_SPEC,
  version: "1.2.0",
  origin: "local",
  appIndex: 0,
  generate(params, ctx) {
    const figi = param(params, "figi", "FIGI:DMG00DEMO111");
    const window = param(params, "window", 20);
    const rng = mulberry32(ctx.seed + (seedOf(figi) % 1_000_000));
    const qh = queryHash("VOLARB", ctx.asOf, [figi, window]);
    const meta = runMeta(ctx.asOf, qh);
    // A shorter realized window reads noisier (deterministic scaling; the stream ignores it).
    const noise = Math.sqrt(20 / Math.max(5, window));
    const realized = TENORS.map((_, i) => round(0.18 + 0.01 * i + normal(rng, 0, 0.01) * noise, 4));
    const implied = realized.map((r) => round(r + 0.02 + normal(rng, 0, 0.008), 4));
    const days = visibleWeekdays(ORIGIN, ctx.asOf);
    let s = 0.02;
    const spread = days.map(() => {
      s = s * 0.97 + normal(rng, 0.0006, 0.004);
      return round(s, 5);
    });
    const last = spread[spread.length - 1] ?? 0;
    const outputs: DemoOutput[] = [
      {
        id: "summary",
        kind: "Kpi",
        rows: 3,
        arrow: buildArrow(
          {
            label: utf8(["Implied − realized", "Window", "Signal"]),
            value: f64([last, window, last > 0.02 ? 1 : 0]),
            display: utf8([`${(last * 100).toFixed(2)} vol pts`, `${window} days`, last > 0.02 ? "Sell vol" : "Neutral"]),
          },
          meta,
        ),
      },
      {
        id: "vols",
        kind: "Table",
        rows: TENORS.length,
        arrow: buildArrow({ tenor: utf8(TENORS), realized: f64(realized), implied: f64(implied), spread: f64(implied.map((v, i) => round(v - (realized[i] ?? 0), 4))) }, { ...meta, key: "tenor" }),
      },
      {
        id: "history",
        kind: "TimeSeries",
        rows: days.length,
        arrow: buildArrow({ time: date(days), spread: f64(spread) }, { ...meta, render: { series: [{ column: "spread", label: "Implied − realized", type: "area" }] } }),
      },
      {
        id: "note",
        kind: "Text",
        rows: 2,
        arrow: buildArrow(
          {
            text: utf8([
              `Spread between ${window}-day realized and at-the-money implied volatility for ${figi}.`,
              "<b>Not HTML</b>: text outputs are rendered as plain text.",
            ]),
          },
          meta,
        ),
      },
    ];
    return { outputs };
  },
};
