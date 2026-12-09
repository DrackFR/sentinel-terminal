// `.BONDRV` Bond Relative Value demo generator (SPEC-0016 §4.13 iii): 12 demo bonds × 3 years of
// daily spreads (a curve level by maturity + a common credit factor + mean-reverting idiosyncratic
// noise). `zmatrix[i][j]` = z-score of today's spread differential (i − j) over `lookback_days`;
// the `pair` param ("rowBond|colBond", set by a matrix click) drives both pair charts, whose
// crosshairs are synced. The 3-year daily history ends at `as_of` (Rule D3).
import { buildArrow, date, f64, utf8, weekdays } from "../arrow";
import { mulberry32, normal, round, uniform } from "../prng";
import { demoFigi } from "../universe";
import { clampWindow } from "./calendar";
import { runMeta, sub } from "./meta";
import { mean, std } from "./series";
import { BONDRV_SPEC } from "./specs";
import { type DemoAppDef, type DemoOutput, param, shortHash } from "./types";

const COUPONS = [4.25, 3.1, 5.0, 2.75, 4.6, 3.85, 6.125, 1.95, 4.0, 5.375, 3.4, 4.875];
const MATURITIES = [2031, 2028, 2034, 2027, 2033, 2030, 2036, 2026, 2029, 2035, 2032, 2038];
const METRIC_SHIFT: Readonly<Record<string, number>> = { "Z-spread": 0, "G-spread": 14, OAS: -9, "I-spread": 6 };

export interface DemoBond {
  readonly figi: string;
  readonly name: string;
  readonly short: string;
}

export function demoBonds(): DemoBond[] {
  return COUPONS.map((c, i) => {
    const m = MATURITIES[i] ?? 2030;
    const cpn = c.toFixed(3).replace(/0$/, "");
    return { figi: demoFigi(i + 1, "BOND"), name: `Demo ${cpn} ${m}`, short: `${cpn} ${String(m).slice(2)}` };
  });
}

/** Rolling z-score of `xs` with a trailing window of `n` (NaN until full). */
function rollingZ(xs: readonly number[], n: number): number[] {
  return xs.map((x, i) => {
    if (i < n - 1) return Number.NaN;
    const w = xs.slice(i - n + 1, i + 1);
    const s = std(w);
    return s > 0 ? (x - mean(w)) / s : 0;
  });
}

export const BONDRV_APP: DemoAppDef = {
  spec: BONDRV_SPEC,
  version: "1.0.0",
  origin: "builtin",
  appIndex: 3,
  templateId: "bond-relative-value",
  generate(params, ctx) {
    const bonds = demoBonds();
    const metric = param(params, "metric", "Z-spread");
    const lookback = Math.max(20, Math.min(750, Math.round(param(params, "lookback_days", 90))));
    const win = clampWindow("2023-12-07", "2026-12-07", ctx.asOf);
    const days = weekdays(win.start, win.end);
    const n = days.length;
    const rng = mulberry32(ctx.seed);
    // Common credit factor (bp) shared by every bond, then each bond's own mean-reverting part.
    const factor: number[] = [];
    let f = 0;
    for (let t = 0; t < n; t += 1) {
      f = f * 0.995 + normal(rng, 0, 1.6);
      factor.push(f);
    }
    const shift = METRIC_SHIFT[metric] ?? 0;
    const spreads = bonds.map((_, b) => {
      const tenor = (MATURITIES[b] ?? 2030) - 2026;
      const level = 55 + tenor * 9 + uniform(rng, -12, 18) + shift * (0.6 + tenor / 12);
      const beta = uniform(rng, 0.7, 1.4);
      let e = 0;
      const out: number[] = [];
      for (let t = 0; t < n; t += 1) {
        e = e * 0.97 + normal(rng, 0, 1.9);
        out.push(round(Math.max(5, level + beta * (factor[t] ?? 0) + e), 1));
      }
      return out;
    });
    const z = bonds.map((_, i) =>
      bonds.map((__, j) => {
        if (i === j) return 0;
        const diff = (spreads[i] ?? []).slice(n - lookback).map((v, k) => v - ((spreads[j] ?? [])[n - lookback + k] ?? 0));
        const s = std(diff);
        return round(s > 0 ? ((diff[diff.length - 1] ?? 0) - mean(diff)) / s : 0, 2);
      }),
    );
    // Default pair: the most extreme off-diagonal cell.
    let bi = 0;
    let bj = 1;
    z.forEach((row, i) =>
      row.forEach((v, j) => {
        if (i !== j && Math.abs(v) > Math.abs(z[bi]?.[bj] ?? 0)) {
          bi = i;
          bj = j;
        }
      }),
    );
    const pairParam = param(params, "pair", "");
    const [pa, pb] = pairParam.split("|");
    const ia = bonds.findIndex((b) => b.name === pa);
    const ib = bonds.findIndex((b) => b.name === pb);
    const chosen = ia >= 0 && ib >= 0 && ia !== ib;
    if (chosen) {
      bi = ia;
      bj = ib;
    }
    const A = bonds[bi] as DemoBond;
    const B = bonds[bj] as DemoBond;

    const qh = shortHash(`BONDRV|${metric}|${lookback}`);
    const meta = runMeta(ctx.asOf, qh, chosen ? undefined : { pair: `${A.name}|${B.name}` });
    const zNow = z[bi]?.[bj] ?? 0;
    const matrixCols: Record<string, ReturnType<typeof f64>> = {};
    const colRender: Record<string, unknown> = {};
    bonds.forEach((b, j) => {
      matrixCols[b.name] = f64(bonds.map((_, i) => (i === j ? null : (z[i]?.[j] ?? null))));
      colRender[b.name] = { label: b.short, format: "num1" };
    });
    const zmatrix = buildArrow(
      { bond: utf8(bonds.map((b) => b.name)), ...matrixCols },
      {
        ...sub(meta, `${metric} differential (row − column) vs its ${lookback}d history · selected ${A.short} − ${B.short} z ${zNow > 0 ? "+" : zNow < 0 ? "−" : ""}${Math.abs(zNow).toFixed(2)}`),
        key: "bond",
        render: { size: "xs", matrix: true, selected: `${A.name}|${B.name}`, columns: { bond: { label: "Bond", width: "112px" }, ...colRender }, heat: { columns: bonds.map((b) => b.name), scale: "diverging", range: 3 } },
      },
    );
    const sa = spreads[bi] ?? [];
    const sb = spreads[bj] ?? [];
    const pairSpread = buildArrow(
      { time: date(days), a: f64(sa), b: f64(sb) },
      {
        ...sub(meta, `${metric}, bp · daily · ${days.length} days to ${win.end}`),
        render: {
          format: "num1",
          sync: "pair",
          series: [
            { column: "a", label: `${A.name} ${metric}`, type: "line", color: "series-1" },
            { column: "b", label: `${B.name} ${metric}`, type: "line", color: "series-2" },
          ],
        },
      },
    );
    const rz = rollingZ(
      sa.map((v, k) => v - (sb[k] ?? 0)),
      lookback,
    );
    const pairZ = buildArrow(
      { time: date(days), z: f64(rz.map((v) => (Number.isFinite(v) ? round(v, 3) : null))) },
      {
        ...sub(meta, `z-score of ${A.short} − ${B.short} · rolling ${lookback}d window · ±2σ = rich / cheap`),
        render: {
          format: "num2",
          sync: "pair",
          series: [{ column: "z", label: `z(${A.short} − ${B.short}), ${lookback}d`, type: "line", color: "series-4" }],
          guides: [
            { value: 2, label: "+2σ" },
            { value: 0, label: "mean" },
            { value: -2, label: "−2σ" },
          ],
        },
      },
    );
    const outputs: DemoOutput[] = [
      { id: "zmatrix", kind: "Table", rows: bonds.length, arrow: zmatrix },
      { id: "pair_spread", kind: "TimeSeries", rows: n, arrow: pairSpread },
      { id: "pair_z", kind: "TimeSeries", rows: n, arrow: pairZ },
    ];
    return { outputs };
  },
};
