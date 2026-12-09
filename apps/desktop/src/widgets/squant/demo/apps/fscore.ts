// `.FSCORE` Factor Scoring Dashboard demo generator (SPEC-0016 §4.13 i): 50 demo equities × 8
// sectors × 24 months. Value (−P/E), quality (ROE), momentum (window return) and growth (revenue
// growth) are z-scored (by sector when `sector_neutral`), optionally winsorized at ±2.5, blended
// with the weights and mapped to 0–100 scores through the normal CDF. The score history ends at the
// last month end ≤ `as_of` (Rule D3).
import { buildArrow, date, f64, utf8 } from "../arrow";
import { mulberry32, normal, round, uniform } from "../prng";
import { SECTORS, demoEquities } from "../universe";
import { asOfMs, monthEndsUpTo, ordinal } from "./calendar";
import { runMeta, sub as subtitled } from "./meta";
import { mean, median, quantile, scoreOf, std, zscores, zscoresBy } from "./series";
import { FSCORE_SPEC } from "./specs";
import { type DemoAppDef, type DemoOutput, param, shortHash } from "./types";

const FACTORS = ["value", "quality", "momentum", "growth"] as const;
const FACTOR_LABELS = ["Value", "Quality", "Momentum", "Growth"];
const MONTHS = 24;
const SCORE_COLS = { final: { label: "Final", format: "num1" }, value: { label: "Value", format: "num1" }, quality: { label: "Quality", format: "num1" }, momentum: { label: "Momentum", format: "num1" }, growth: { label: "Growth", format: "num1" } } as const;
/** One colour per score across the app's charts (fixed series order: final = accent). */
const SCORE_SERIES = [
  { column: "final", label: "Final", color: "series-1" },
  { column: "value", label: "Value", color: "series-3" },
  { column: "quality", label: "Quality", color: "series-4" },
  { column: "momentum", label: "Momentum", color: "series-5" },
  { column: "growth", label: "Growth", color: "series-6" },
] as const;
/** 0–100 scores on the diverging heat ramp around the neutral 50. */
const SCORE_HEAT = { columns: ["final", "value", "quality", "momentum", "growth"], scale: "diverging", mid: 50, range: 40 } as const;
const MONTH_NAMES = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];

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
    // Security detail selection: the requested FIGI, else the top-ranked name (reported back).
    const wanted = param(params, "security", "");
    const sel = eq.findIndex((e) => e.figi === wanted);
    const si = sel >= 0 ? sel : (order[0] ?? 0);
    const me = eq[si] ?? eq[0];
    const meta = runMeta(ctx.asOf, qh, sel >= 0 ? undefined : { security: me?.figi ?? "" });
    const basis = `${neutral ? "sector-neutral" : "universe"} z${winsor ? ", winsorized ±2.5" : ""}`;
    const scoreCols = (idx: readonly number[]) => ({
      final: f64(idx.map((i) => final[i] ?? null)),
      value: f64(idx.map((i) => sub[0]?.[i] ?? null)),
      quality: f64(idx.map((i) => sub[1]?.[i] ?? null)),
      momentum: f64(idx.map((i) => sub[2]?.[i] ?? null)),
      growth: f64(idx.map((i) => sub[3]?.[i] ?? null)),
    });
    const heat = SCORE_HEAT;

    const finalTable = buildArrow(
      {
        rank: f64(order.map((i) => rankOf.get(i) ?? 0)),
        figi: utf8(order.map((i) => eq[i]?.figi ?? "")),
        security: utf8(order.map((i) => eq[i]?.name ?? "")),
        ticker: utf8(order.map((i) => eq[i]?.ticker ?? "")),
        sector: utf8(order.map((i) => eq[i]?.sector ?? "")),
        ...scoreCols(order),
      },
      { ...subtitled(meta, `0–100 score · ${basis} · ${eq.length} securities`), key: "figi", render: { columns: { rank: { label: "#", format: "num0", width: "44px" }, figi: { hidden: true }, ...SCORE_COLS }, heat } },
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
        ...subtitled(meta, `raw factors and ${basis} · momentum ${window}`),
        key: "figi",
        render: {
          columns: {
            figi: { hidden: true },
            pe: { label: "P/E", format: "num1" },
            roe: { label: "ROE", format: "pct1" },
            momentum_ret: { label: `Return ${window}`, format: "spct1", tone: "signed" },
            rev_growth: { label: "Rev growth", format: "spct1", tone: "signed" },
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
    const rank = rankOf.get(si) ?? 1;
    const fs = final[si] ?? 0;
    const pctile = Math.round(((eq.length - rank) / (eq.length - 1)) * 100);
    // Monthly score history: an AR(1) walk backwards from today's scores (deterministic per
    // security), on the month ends up to as_of.
    const hrng = mulberry32(ctx.seed + 7919 * (si + 1));
    const months = monthEndsUpTo(asOfMs(ctx.asOf), MONTHS).slice(-12).reverse();
    const hist: number[][] = [[fs], [sub[0]?.[si] ?? 50], [sub[1]?.[si] ?? 50], [sub[2]?.[si] ?? 50], [sub[3]?.[si] ?? 50]];
    for (let m = 1; m < months.length; m += 1)
      for (const series of hist) {
        const prev = series[m - 1] ?? 50;
        series.push(round(Math.max(1, Math.min(99, prev + 0.12 * (50 - prev) + normal(hrng, 0, series === hist[2] ? 9 : 5))), 1));
      }
    const finalHist = hist[0] ?? [];
    const prevFinal = finalHist[1] ?? fs;
    const prevMonth = months[1] !== undefined ? (MONTH_NAMES[new Date(months[1]).getUTCMonth()] ?? "") : "";
    // Rank the previous score would have had in today's cross-section (a cheap "rank then").
    const prevRank = 1 + final.filter((f, i) => i !== si && f > prevFinal).length;
    const sectorIdx = order.filter((i) => eq[i]?.sector === me?.sector);
    const sectorRank = sectorIdx.indexOf(si) + 1;
    const factorScores = sub.map((col) => col[si] ?? 50);
    const best = factorScores.indexOf(Math.max(...factorScores));
    const worst = factorScores.indexOf(Math.min(...factorScores));
    const signedText = (v: number, dp: number): string => `${v > 0 ? "+" : v < 0 ? "−" : "±"}${Math.abs(v).toFixed(dp)}`;
    const dFinal = round(fs - prevFinal, 1);
    const dRank = prevRank - rank;
    const kpi = buildArrow(
      {
        label: utf8(["Final score", "Rank", "Percentile", "Sector rank", "Strongest factor"]),
        value: f64([fs, rank, pctile, sectorRank, factorScores[best] ?? null]),
        display: utf8([fs.toFixed(1), `${rank} / ${eq.length}`, ordinal(pctile), `${sectorRank} / ${sectorIdx.length}`, FACTOR_LABELS[best] ?? ""]),
        sub: utf8([
          `${me?.name ?? ""} · ${me?.ticker ?? ""}`,
          "of the universe",
          "vs universe",
          me?.sector ?? "",
          `${(factorScores[best] ?? 0).toFixed(1)} · weakest ${FACTOR_LABELS[worst] ?? ""} ${(factorScores[worst] ?? 0).toFixed(1)}`,
        ]),
        delta: utf8([
          `${signedText(dFinal, 1)} vs ${prevMonth}`,
          dRank === 0 ? `unchanged vs ${prevMonth}` : `${dRank > 0 ? "+" : "−"}${Math.abs(dRank)} places vs ${prevMonth}`,
          "",
          "",
          "",
        ]),
        delta_tone: utf8([dFinal > 0 ? "up" : dFinal < 0 ? "down" : "neutral", dRank > 0 ? "up" : dRank < 0 ? "down" : "neutral", "", "", ""]),
        spark: utf8([[...finalHist].reverse().join(","), "", "", "", [...(hist[best + 1] ?? [])].reverse().join(",")]),
        spark_label: utf8(["12m", "", "", "", "12m"]),
      },
      subtitled(meta, `${me?.name ?? ""} · month end ${months[0] !== undefined ? new Date(months[0]).toISOString().slice(0, 10) : ""}`),
    );
    const evolution = buildArrow(
      {
        month: date(months),
        final: f64(hist[0] ?? []),
        value: f64(hist[1] ?? []),
        quality: f64(hist[2] ?? []),
        momentum: f64(hist[3] ?? []),
        growth: f64(hist[4] ?? []),
      },
      {
        ...subtitled(meta, "0–100 · month end, last 12 months"),
        key: "month",
        render: { size: "xs", columns: { month: { label: "Month", format: "date", width: "80px" }, ...SCORE_COLS }, chart: { x: "month", series: SCORE_SERIES, format: "num0", yMin: 0, yMax: 100 } },
      },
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
      {
        ...subtitled(meta, `${me?.sector ?? ""} · top ${peerIdx.length} peers by final score`),
        key: "figi",
        render: { size: "xs", selected: me?.figi ?? "", columns: { figi: { hidden: true }, rank: { label: "#", format: "num0", width: "40px" }, ...SCORE_COLS }, heat: SCORE_HEAT },
      },
    );
    const peerMedian = sub.map((col) => round(median(peerIdx.map((i) => col[i] ?? 50)), 1));
    const radar = buildArrow(
      { axis: utf8(FACTOR_LABELS), security: f64(sub.map((col) => col[si] ?? 0)), peer_median: f64(peerMedian) },
      {
        ...subtitled(meta, "0–100 factor scores · dashed = sector peer median"),
        render: {
          min: 0,
          max: 100,
          format: "num0",
          series: [
            { column: "security", label: me?.name ?? "Security", color: "series-1", note: `avg ${mean(factorScores).toFixed(1)}` },
            { column: "peer_median", label: "Peer median", color: "series-2", dash: "dashed", note: `avg ${mean(peerMedian).toFixed(1)}` },
          ],
        },
      },
    );
    const bins = Array.from({ length: 20 }, (_, b) => `${b * 5}–${b * 5 + 5}`);
    const binOf = (f: number): number => Math.min(19, Math.floor(f / 5));
    const counts = new Array<number>(20).fill(0);
    for (const f of final) counts[binOf(f)] = (counts[binOf(f)] ?? 0) + 1;
    const q25 = round(quantile(final, 0.25), 1);
    const q50 = round(quantile(final, 0.5), 1);
    const q75 = round(quantile(final, 0.75), 1);
    const avg = round(mean(final), 1);
    const dist = buildArrow(
      { category: utf8(bins), securities: f64(counts) },
      {
        ...subtitled(meta, `final score · 5-point bins · ${eq.length} securities`),
        render: {
          highlight: bins[binOf(fs)],
          highlightLabel: `${me?.name ?? ""} ${fs.toFixed(1)}`,
          marked: { categories: [...new Set(peerIdx.map((i) => bins[binOf(final[i] ?? 0)] ?? ""))], label: `${me?.sector ?? "Sector"} peers` },
          format: "num0",
          yLabel: "Securities",
          range: [0, 100],
          xBands: [{ from: q25, to: q75, label: "" }],
          xGuides: [
            { value: q25, label: `P25 ${q25.toFixed(1)}` },
            { value: q50, label: `Median ${q50.toFixed(1)}` },
            { value: avg, label: `Mean ${avg.toFixed(1)}` },
            { value: q75, label: `P75 ${q75.toFixed(1)}` },
          ],
          series: [{ column: "securities", label: "Universe" }],
        },
      },
    );

    const outputs: DemoOutput[] = [
      { id: "final", kind: "Table", rows: eq.length, arrow: finalTable },
      { id: "quant", kind: "Table", rows: eq.length, arrow: quantTable },
      { id: "kpi", kind: "Kpi", rows: 5, arrow: kpi },
      { id: "evolution", kind: "Table", rows: months.length, arrow: evolution },
      { id: "peers", kind: "Table", rows: peerRows.length, arrow: peers },
      { id: "radar", kind: "Radar", rows: FACTORS.length, arrow: radar },
      { id: "dist", kind: "Bar", rows: bins.length, arrow: dist },
    ];
    return { outputs };
  },
};
