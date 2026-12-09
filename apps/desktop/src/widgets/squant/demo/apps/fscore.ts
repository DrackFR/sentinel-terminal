// `.FSCORE` Factor Scoring Dashboard demo generator (SPEC-0016 §4.13 i): 50 demo equities × 8
// sectors. Value (−P/E), quality (ROE), momentum (window return) and growth (revenue growth) are
// z-scored (by sector when `sector_neutral`), optionally winsorized at ±2.5, blended with the weights
// and mapped to 0–100 scores. Point in time (Rule D3): every security's fundamentals run month by
// month on a fixed calendar from Jan 2015 with its own seeded stream; a run scores the last month end
// visible at `as_of` (midnight rule) and its history is the same scoring at the 11 month ends before,
// so a month's scores never change with the as_of that shows them.
import { buildArrow, date, f64, utf8 } from "../arrow";
import { mulberry32, normal, round, uniform } from "../prng";
import { SECTORS, demoEquities } from "../universe";
import { ordinal, visibleMonthEnds } from "./calendar";
import { emptyRun, queryHash, runMeta, sub as subtitled } from "./meta";
import { mean, median, quantile, scoreOf, std, zscores, zscoresBy } from "./series";
import { FSCORE_SPEC } from "./specs";
import { type DemoAppDef, type DemoOutput, param } from "./types";

const FACTORS = ["value", "quality", "momentum", "growth"] as const;
const FACTOR_LABELS = ["Value", "Quality", "Momentum", "Growth"];
/** Months of score history shown (chart + table). */
const HISTORY = 12;
/** Fixed origin of every monthly path (Rule D3: a fixed calendar, then sliced at as_of). */
const ORIGIN = Date.UTC(2015, 0, 1);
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
const MOMENTUM_MONTHS: Readonly<Record<string, number>> = { "3M": 3, "6M": 6, "12M": 12 };

/** Raw monthly fundamentals of one security on the fixed calendar (index = month since ORIGIN). */
interface Fundamentals {
  readonly pe: number[];
  readonly roe: number[];
  readonly growth: number[];
  /** Monthly log return. */
  readonly ret: number[];
}

/**
 * Monthly paths of every security from ORIGIN through the last visible month (one seeded stream per
 * security, drawn month by month, so the value of a month never depends on the as_of asked for).
 */
function fundamentals(seed: number, months: number): Fundamentals[] {
  const srng = mulberry32(seed);
  const sectorPe = SECTORS.map(() => uniform(srng, 11, 26));
  const sectorRoe = SECTORS.map(() => uniform(srng, 0.08, 0.2));
  return demoEquities(50, 8).map((_, i) => {
    const r = mulberry32(seed + 7_919 * (i + 1));
    const peLevel = Math.log((sectorPe[i % 8] ?? 16) * Math.exp(normal(r, 0, 0.3)));
    const peOutlier = r() < 0.06 ? 25 : 0;
    const roeLevel = (sectorRoe[i % 8] ?? 0.12) + normal(r, 0, 0.05);
    const growthLevel = normal(r, 0.06, 0.08) + (r() < 0.05 ? 0.35 : 0);
    const drift = normal(r, 0.006, 0.012);
    const f: Fundamentals = { pe: [], roe: [], growth: [], ret: [] };
    let x = 0;
    let y = 0;
    let g = 0;
    for (let k = 0; k < months; k += 1) {
      x = 0.85 * x + normal(r, 0, 0.06);
      y = 0.8 * y + normal(r, 0, 0.012);
      g = 0.8 * g + normal(r, 0, 0.02);
      f.pe.push(round(Math.max(5, Math.exp(peLevel + x) + peOutlier), 2));
      f.roe.push(round(roeLevel + y, 4));
      f.growth.push(round(growthLevel + g, 4));
      f.ret.push(normal(r, drift, 0.045));
    }
    return f;
  });
}

interface Scoring {
  readonly final: number[];
  /** Sub-scores per factor (value, quality, momentum, growth). */
  readonly sub: number[][];
  /** Factor z-scores per factor. */
  readonly z: number[][];
  readonly momentum: number[];
}

export const FSCORE_APP: DemoAppDef = {
  spec: FSCORE_SPEC,
  version: "1.0.0",
  origin: "builtin",
  appIndex: 1,
  templateId: "factor-scoring",
  generate(params, ctx) {
    const eq = demoEquities(50, 8);
    const w = [param(params, "w_value", 0.3), param(params, "w_quality", 0.25), param(params, "w_momentum", 0.25), param(params, "w_growth", 0.2)].map((x) => Math.max(0, x));
    const wSum = w.reduce((a, b) => a + b, 0) || 1;
    const window = param<string>(params, "momentum_window", "6M");
    const momN = MOMENTUM_MONTHS[window] ?? 6;
    const neutral = param(params, "sector_neutral", true);
    const winsor = param(params, "winsorize", true);
    const sectors = eq.map((e) => e.sector);
    const qh = queryHash("FSCORE", ctx.asOf, [w.join(","), window, neutral, winsor]);

    // Month ends visible at as_of (midnight rule); every path runs on this fixed calendar.
    const months = visibleMonthEnds(ORIGIN, ctx.asOf);
    const nm = months.length;
    if (nm === 0) return emptyRun(FSCORE_SPEC, runMeta(ctx.asOf, qh), "no month end of the score history is visible at this as_of");
    const fund = fundamentals(ctx.seed, nm);

    const z = (xs: readonly number[]): number[] => {
      const raw = neutral ? zscoresBy(xs, sectors) : zscores(xs);
      return winsor ? raw.map((v) => Math.max(-2.5, Math.min(2.5, v))) : raw;
    };
    /** The cross-sectional scoring at month k (only data of that month and before). */
    const scoreAt = (k: number): Scoring => {
      const momentum = fund.map((f) => round(Math.exp(f.ret.slice(Math.max(0, k - momN + 1), k + 1).reduce((a, b) => a + b, 0)) - 1, 4));
      const zf = [z(fund.map((f) => -(f.pe[k] ?? 0))), z(fund.map((f) => f.roe[k] ?? 0)), z(momentum), z(fund.map((f) => f.growth[k] ?? 0))];
      const composite = eq.map((_, i) => zf.reduce((acc, col, j) => acc + (w[j] ?? 0) * (col[i] ?? 0), 0) / wSum);
      const cs = std(composite) || 1;
      return { final: composite.map((c) => scoreOf(c / cs)), sub: zf.map((col) => col.map(scoreOf)), z: zf, momentum };
    };
    const last = nm - 1;
    const now = scoreAt(last);
    const { final, sub } = now;
    const zf = now.z;
    const rankIn = (s: readonly number[]): Map<number, number> => {
      const order = eq.map((_, i) => i).sort((a, b) => (s[b] ?? 0) - (s[a] ?? 0) || a - b);
      return new Map(order.map((i, r) => [i, r + 1]));
    };
    const order = eq.map((_, i) => i).sort((a, b) => (final[b] ?? 0) - (final[a] ?? 0) || a - b);
    const rankOf = rankIn(final);
    const asOfMonth = new Date(months[last] ?? 0).toISOString().slice(0, 10);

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

    const finalTable = buildArrow(
      {
        rank: f64(order.map((i) => rankOf.get(i) ?? 0)),
        figi: utf8(order.map((i) => eq[i]?.figi ?? "")),
        security: utf8(order.map((i) => eq[i]?.name ?? "")),
        ticker: utf8(order.map((i) => eq[i]?.ticker ?? "")),
        sector: utf8(order.map((i) => eq[i]?.sector ?? "")),
        ...scoreCols(order),
      },
      { ...subtitled(meta, `0–100 score · ${basis} · ${eq.length} securities · month end ${asOfMonth}`), key: "figi", render: { columns: { rank: { label: "#", format: "num0", width: "44px" }, figi: { hidden: true }, ...SCORE_COLS }, heat: SCORE_HEAT } },
    );
    const quantTable = buildArrow(
      {
        figi: utf8(order.map((i) => eq[i]?.figi ?? "")),
        security: utf8(order.map((i) => eq[i]?.name ?? "")),
        sector: utf8(order.map((i) => eq[i]?.sector ?? "")),
        pe: f64(order.map((i) => fund[i]?.pe[last] ?? null)),
        roe: f64(order.map((i) => fund[i]?.roe[last] ?? null)),
        momentum_ret: f64(order.map((i) => now.momentum[i] ?? null)),
        rev_growth: f64(order.map((i) => fund[i]?.growth[last] ?? null)),
        z_value: f64(order.map((i) => round(zf[0]?.[i] ?? 0, 2))),
        z_quality: f64(order.map((i) => round(zf[1]?.[i] ?? 0, 2))),
        z_momentum: f64(order.map((i) => round(zf[2]?.[i] ?? 0, 2))),
        z_growth: f64(order.map((i) => round(zf[3]?.[i] ?? 0, 2))),
      },
      {
        ...subtitled(meta, `raw factors and ${basis} · momentum ${window} · month end ${asOfMonth}`),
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
    // Monthly score history: the same scoring at each of the last visible month ends (newest
    // first). A month's scores depend only on that month's cross-section, never on the as_of.
    const histK = Array.from({ length: Math.min(HISTORY, nm) }, (_, j) => last - j);
    const histScores = histK.map((k) => (k === last ? now : scoreAt(k)));
    const histMonths = histK.map((k) => months[k] ?? 0);
    const hist: number[][] = [histScores.map((s) => s.final[si] ?? 50), ...[0, 1, 2, 3].map((f) => histScores.map((s) => s.sub[f]?.[si] ?? 50))];
    const finalHist = hist[0] ?? [];
    const prevFinal = finalHist[1] ?? fs;
    const prevMonth = histMonths[1] !== undefined ? (MONTH_NAMES[new Date(histMonths[1]).getUTCMonth()] ?? "") : "";
    const prevRank = histScores[1] !== undefined ? (rankIn(histScores[1].final).get(si) ?? rank) : rank;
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
          prevMonth !== "" ? `${signedText(dFinal, 1)} vs ${prevMonth}` : "",
          prevMonth === "" ? "" : dRank === 0 ? `unchanged vs ${prevMonth}` : `${dRank > 0 ? "+" : "−"}${Math.abs(dRank)} places vs ${prevMonth}`,
          "",
          "",
          "",
        ]),
        delta_tone: utf8([dFinal > 0 ? "up" : dFinal < 0 ? "down" : "neutral", dRank > 0 ? "up" : dRank < 0 ? "down" : "neutral", "", "", ""]),
        spark: utf8([[...finalHist].reverse().join(","), "", "", "", [...(hist[best + 1] ?? [])].reverse().join(",")]),
        spark_label: utf8([`${histK.length}m`, "", "", "", `${histK.length}m`]),
      },
      subtitled(meta, `${me?.name ?? ""} · month end ${asOfMonth}`),
    );
    const evolution = buildArrow(
      {
        month: date(histMonths),
        final: f64(hist[0] ?? []),
        value: f64(hist[1] ?? []),
        quality: f64(hist[2] ?? []),
        momentum: f64(hist[3] ?? []),
        growth: f64(hist[4] ?? []),
      },
      {
        ...subtitled(meta, `0–100 · month end, last ${histK.length} months`),
        key: "month",
        render: { size: "xs", columns: { month: { label: "Month", format: "date", width: "88px" }, ...SCORE_COLS }, chart: { x: "month", series: SCORE_SERIES } },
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
    // Score distribution: the universe, the sector peers stacked on it and the security itself.
    const bins = Array.from({ length: 20 }, (_, b) => `${b * 5}–${b * 5 + 5}`);
    const binOf = (f: number): number => Math.max(0, Math.min(19, Math.floor(f / 5)));
    const sectorPeers = eq.flatMap((e, i) => (e.sector === me?.sector && i !== si ? [i] : []));
    const peerSet = new Set(sectorPeers);
    const others = new Array<number>(20).fill(0);
    const peerCounts = new Array<number>(20).fill(0);
    const selfCounts = new Array<number>(20).fill(0);
    final.forEach((f, i) => {
      const target = i === si ? selfCounts : peerSet.has(i) ? peerCounts : others;
      target[binOf(f)] = (target[binOf(f)] ?? 0) + 1;
    });
    const q25 = round(quantile(final, 0.25), 1);
    const q50 = round(quantile(final, 0.5), 1);
    const q75 = round(quantile(final, 0.75), 1);
    const avg = round(mean(final), 1);
    const peerLabel = `${me?.sector ?? "Sector"} peers`;
    const dist = buildArrow(
      { category: utf8(bins), universe: f64(others), peers: f64(peerCounts), security: f64(selfCounts) },
      {
        ...subtitled(meta, `final score · 5-point bins · ${eq.length} securities · ${sectorPeers.length} ${peerLabel.toLowerCase()} stacked`),
        render: {
          mode: "stacked",
          highlight: bins[binOf(fs)],
          highlightLabel: `${me?.name ?? ""} ${fs.toFixed(1)}`,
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
          series: [
            { column: "universe", label: "Universe", color: "text-ghost" },
            { column: "peers", label: peerLabel, color: "text-muted" },
            { column: "security", label: me?.name ?? "Security", color: "accent" },
          ],
        },
      },
    );

    const outputs: DemoOutput[] = [
      { id: "final", kind: "Table", rows: eq.length, arrow: finalTable },
      { id: "quant", kind: "Table", rows: eq.length, arrow: quantTable },
      { id: "kpi", kind: "Kpi", rows: 5, arrow: kpi },
      { id: "evolution", kind: "Table", rows: histMonths.length, arrow: evolution },
      { id: "peers", kind: "Table", rows: peerRows.length, arrow: peers },
      { id: "radar", kind: "Radar", rows: FACTORS.length, arrow: radar },
      { id: "dist", kind: "Bar", rows: bins.length, arrow: dist },
    ];
    return { outputs };
  },
};
