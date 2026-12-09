// `.FSCORE` Factor Scoring Dashboard demo generator (SPEC-0016 §4.13 i): 50 demo equities × 8
// sectors × 24 months. Value (−P/E), quality (ROE), momentum (window return) and growth (revenue
// growth) are z-scored (by sector when `sector_neutral`), optionally winsorized at ±2.5, blended
// with the weights and mapped to 0–100 scores through the normal CDF.
import { buildArrow, date, f64, monthEnds, utf8 } from "../arrow";
import { mulberry32, normal, round, uniform } from "../prng";
import { DEMO_AS_OF_DATE, SECTORS, demoEquities } from "../universe";
import { median, scoreOf, std, zscores, zscoresBy } from "./series";
import { FSCORE_SPEC } from "./specs";
import { type DemoAppDef, type DemoOutput, param, shortHash } from "./types";

const FACTORS = ["value", "quality", "momentum", "growth"] as const;
const FACTOR_LABELS = ["Value", "Quality", "Momentum", "Growth"];
const MONTHS = 24;
const SCORE_COLS = { final: { label: "Final", format: "num1" }, value: { label: "Value", format: "num1" }, quality: { label: "Quality", format: "num1" }, momentum: { label: "Momentum", format: "num1" }, growth: { label: "Growth", format: "num1" } } as const;

export const FSCORE_APP: DemoAppDef = {
  spec: FSCORE_SPEC,
  version: "1.0.0",
  origin: "builtin",
  appIndex: 1,
  templateId: "factor-scoring",
  generate(params, ctx) {
    const eq = demoEquities(50, 8);
    const rng = mulberry32(ctx.seed);
    const w = [param(params, "w_value", 0.3), param(params, "w_quality", 0.25), param(params, "w_momentum", 0.25), param(params, "w_growth", 0.2)].map((x) => Math.max(0, x));
    const wSum = w.reduce((a, b) => a + b, 0) || 1;
    const window = param<string>(params, "momentum_window", "6M");
    const neutral = param(params, "sector_neutral", true);
    const winsor = param(params, "winsorize", true);
    const sectors = eq.map((e) => e.sector);

    // Raw fundamentals: sector level + idiosyncratic part (a few outliers so winsorizing matters).
    const sectorPe = SECTORS.map(() => uniform(rng, 11, 26));
    const sectorRoe = SECTORS.map(() => uniform(rng, 0.08, 0.2));
    const pe = eq.map((_, i) => round(Math.max(5, (sectorPe[i % 8] ?? 16) * Math.exp(normal(rng, 0, 0.3)) + (rng() < 0.06 ? 25 : 0)), 2));
    const roe = eq.map((_, i) => round((sectorRoe[i % 8] ?? 0.12) + normal(rng, 0, 0.05), 4));
    const mom = { "3M": [] as number[], "6M": [] as number[], "12M": [] as number[] };
    for (let i = 0; i < eq.length; i += 1) {
      const drift = normal(rng, 0.006, 0.012);
      const m3 = normal(rng, drift * 3, 0.07);
      const m6 = m3 + normal(rng, drift * 3, 0.07);
      const m12 = m6 + normal(rng, drift * 6, 0.1);
      mom["3M"].push(round(m3, 4));
      mom["6M"].push(round(m6, 4));
      mom["12M"].push(round(m12, 4));
    }
    const growth = eq.map(() => round(normal(rng, 0.06, 0.08) + (rng() < 0.05 ? 0.35 : 0), 4));
    const momentum = mom[window === "3M" || window === "12M" ? window : "6M"];

    const z = (xs: readonly number[]): number[] => {
      const raw = neutral ? zscoresBy(xs, sectors) : zscores(xs);
      return winsor ? raw.map((v) => Math.max(-2.5, Math.min(2.5, v))) : raw;
    };
    const zf = [z(pe.map((v) => -v)), z(roe), z(momentum), z(growth)];
    const composite = eq.map((_, i) => zf.reduce((acc, col, k) => acc + (w[k] ?? 0) * (col[i] ?? 0), 0) / wSum);
    const cs = std(composite) || 1;
    const final = composite.map((c) => scoreOf(c / cs));
    const sub = zf.map((col) => col.map(scoreOf));
    const order = eq.map((_, i) => i).sort((a, b) => (final[b] ?? 0) - (final[a] ?? 0) || a - b);
    const rankOf = new Map<number, number>();
    order.forEach((i, r) => rankOf.set(i, r + 1));

    const qh = shortHash(`FSCORE|${w.join(",")}|${window}|${neutral}|${winsor}`);
    const meta = { asOf: ctx.asOf, queryHash: qh };
    const scoreCols = (idx: readonly number[]) => ({
      final: f64(idx.map((i) => final[i] ?? null)),
      value: f64(idx.map((i) => sub[0]?.[i] ?? null)),
      quality: f64(idx.map((i) => sub[1]?.[i] ?? null)),
      momentum: f64(idx.map((i) => sub[2]?.[i] ?? null)),
      growth: f64(idx.map((i) => sub[3]?.[i] ?? null)),
    });
    const heat = { columns: ["final", "value", "quality", "momentum", "growth"], scale: "sequential", range: 100 };

    const finalTable = buildArrow(
      {
        rank: f64(order.map((i) => rankOf.get(i) ?? 0)),
        figi: utf8(order.map((i) => eq[i]?.figi ?? "")),
        security: utf8(order.map((i) => eq[i]?.name ?? "")),
        ticker: utf8(order.map((i) => eq[i]?.ticker ?? "")),
        sector: utf8(order.map((i) => eq[i]?.sector ?? "")),
        ...scoreCols(order),
      },
      { ...meta, key: "figi", render: { columns: { rank: { label: "#", format: "num0", width: "44px" }, figi: { hidden: true }, ...SCORE_COLS }, heat } },
    );
    const quantTable = buildArrow(
      {
        figi: utf8(order.map((i) => eq[i]?.figi ?? "")),
        security: utf8(order.map((i) => eq[i]?.name ?? "")),
        sector: utf8(order.map((i) => eq[i]?.sector ?? "")),
        pe: f64(order.map((i) => pe[i] ?? null)),
        roe: f64(order.map((i) => roe[i] ?? null)),
        momentum_ret: f64(order.map((i) => momentum[i] ?? null)),
        rev_growth: f64(order.map((i) => growth[i] ?? null)),
        z_value: f64(order.map((i) => round(zf[0]?.[i] ?? 0, 2))),
        z_quality: f64(order.map((i) => round(zf[1]?.[i] ?? 0, 2))),
        z_momentum: f64(order.map((i) => round(zf[2]?.[i] ?? 0, 2))),
        z_growth: f64(order.map((i) => round(zf[3]?.[i] ?? 0, 2))),
      },
      {
        ...meta,
        key: "figi",
        render: {
          columns: {
            figi: { hidden: true },
            pe: { label: "P/E", format: "num1" },
            roe: { label: "ROE", format: "pct1" },
            momentum_ret: { label: `Return ${window}`, format: "pct1" },
            rev_growth: { label: "Rev growth", format: "pct1" },
            z_value: { label: "Z value", format: "signed" },
            z_quality: { label: "Z quality", format: "signed" },
            z_momentum: { label: "Z momentum", format: "signed" },
            z_growth: { label: "Z growth", format: "signed" },
          },
          heat: { columns: ["z_value", "z_quality", "z_momentum", "z_growth"], scale: "diverging", range: 2.5 },
        },
      },
    );

    // ---- Security detail ----
    const wanted = param(params, "security", "");
    const sel = eq.findIndex((e) => e.figi === wanted);
    const si = sel >= 0 ? sel : (order[0] ?? 0);
    const me = eq[si] ?? eq[0];
    const rank = rankOf.get(si) ?? 1;
    const fs = final[si] ?? 0;
    const pctile = Math.round(((eq.length - rank) / (eq.length - 1)) * 100);
    const kpi = buildArrow(
      {
        label: utf8(["Final score", "Rank", "Percentile", "Sector"]),
        value: f64([fs, rank, pctile, null]),
        display: utf8([fs.toFixed(1), `${rank} / ${eq.length}`, `${pctile}th`, me?.sector ?? ""]),
        sub: utf8([`${me?.name ?? ""} · ${me?.ticker ?? ""}`, "of the universe", "vs universe", `${sectors.filter((s) => s === me?.sector).length} members`]),
      },
      meta,
    );
    // Monthly score history: an AR(1) walk backwards from today's scores (deterministic per security).
    const hrng = mulberry32(ctx.seed + 7919 * (si + 1));
    const months = monthEnds(DEMO_AS_OF_DATE, MONTHS).slice(-12).reverse();
    const hist: number[][] = [[fs], [sub[0]?.[si] ?? 50], [sub[1]?.[si] ?? 50], [sub[2]?.[si] ?? 50], [sub[3]?.[si] ?? 50]];
    for (let m = 1; m < months.length; m += 1)
      for (const series of hist) {
        const prev = series[m - 1] ?? 50;
        series.push(round(Math.max(1, Math.min(99, prev + 0.12 * (50 - prev) + normal(hrng, 0, series === hist[2] ? 9 : 5))), 1));
      }
    const evolution = buildArrow(
      {
        month: date(months),
        final: f64(hist[0] ?? []),
        value: f64(hist[1] ?? []),
        quality: f64(hist[2] ?? []),
        momentum: f64(hist[3] ?? []),
        growth: f64(hist[4] ?? []),
      },
      { ...meta, key: "month", render: { size: "xs", columns: { month: { label: "Month", format: "date" }, ...SCORE_COLS } } },
    );
    const peerIdx = order.filter((i) => eq[i]?.sector === me?.sector && i !== si).slice(0, 5);
    const peerRows = [si, ...peerIdx].sort((a, b) => (rankOf.get(a) ?? 0) - (rankOf.get(b) ?? 0));
    const peers = buildArrow(
      {
        figi: utf8(peerRows.map((i) => eq[i]?.figi ?? "")),
        security: utf8(peerRows.map((i) => eq[i]?.name ?? "")),
        rank: f64(peerRows.map((i) => rankOf.get(i) ?? 0)),
        ...scoreCols(peerRows),
      },
      { ...meta, key: "figi", render: { size: "xs", selected: me?.figi ?? "", columns: { figi: { hidden: true }, rank: { label: "#", format: "num0" }, ...SCORE_COLS } } },
    );
    const peerMedian = sub.map((col) => round(median(peerIdx.map((i) => col[i] ?? 50)), 1));
    const radar = buildArrow(
      { axis: utf8(FACTOR_LABELS), security: f64(sub.map((col) => col[si] ?? 0)), peer_median: f64(peerMedian) },
      { ...meta, render: { min: 0, max: 100, format: "num0", series: [{ column: "security", label: me?.name ?? "Security" }, { column: "peer_median", label: "Peer median", dashed: true }] } },
    );
    const bins = Array.from({ length: 20 }, (_, b) => `${b * 5}–${b * 5 + 5}`);
    const counts = new Array<number>(20).fill(0);
    for (const f of final) counts[Math.min(19, Math.floor(f / 5))] = (counts[Math.min(19, Math.floor(f / 5))] ?? 0) + 1;
    const dist = buildArrow(
      { category: utf8(bins), securities: f64(counts) },
      { ...meta, render: { highlight: bins[Math.min(19, Math.floor(fs / 5))], format: "num0", series: [{ column: "securities", label: "Securities" }] } },
    );

    const outputs: DemoOutput[] = [
      { id: "final", kind: "Table", rows: eq.length, arrow: finalTable },
      { id: "quant", kind: "Table", rows: eq.length, arrow: quantTable },
      { id: "kpi", kind: "Kpi", rows: 4, arrow: kpi },
      { id: "evolution", kind: "Table", rows: months.length, arrow: evolution },
      { id: "peers", kind: "Table", rows: peerRows.length, arrow: peers },
      { id: "radar", kind: "Radar", rows: FACTORS.length, arrow: radar },
      { id: "dist", kind: "Bar", rows: bins.length, arrow: dist },
    ];
    return { outputs };
  },
};
