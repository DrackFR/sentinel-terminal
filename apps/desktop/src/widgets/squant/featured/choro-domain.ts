// Choropleth colour domain (SPEC-0016 §4.5, §4.12): the pure rule the app's `Choropleth` renderer
// applies, so the Featured miniature colours countries and labels its scale bar exactly like the app.
// Replicates `apps/renderers/choropleth.ts` (`choroModel`) — featured/ may not import apps/ values;
// a change to the rule there must be mirrored here (`__tests__/featured-thumbs.test.ts` pins both).
//   sequential: domain [q0, q90] (q90 only with ≥ 10 values; "≥" marks the cap), ramp position
//               1/3 + 2/3 · clamp((v − lo) / (hi − lo)) on the positive heat stops;
//   diverging:  spread = 90th percentile of |v − mid| (≥ 10 values, else the max), t = clamp((v −
//               mid) / spread, −1, 1), position 0.15 + 0.85 · |t| on the positive or negative stops.

export interface ChoroDomain {
  readonly diverging: boolean;
  readonly mid: number;
  /** Sequential domain (lowest value, capped high end). */
  readonly vMin: number;
  readonly vMax: number;
  /** Sequential: the high end is the 90th percentile, below the true maximum. */
  readonly capped: boolean;
  /** Diverging half-width (90th percentile of |v − mid|). */
  readonly spread: number;
  /** Diverging: the spread is a percentile (≥ 10 values), so both ends are marked "≤"/"≥". */
  readonly spreadCapped: boolean;
  /** Number of finite values. */
  readonly count: number;
}

export function choroDomain(values: readonly number[], diverging: boolean, mid = 0): ChoroDomain {
  const finite = values.filter((v) => Number.isFinite(v)).sort((a, b) => a - b);
  const q = (p: number): number => finite[Math.min(finite.length - 1, Math.max(0, Math.round((finite.length - 1) * p)))] ?? 0;
  const vMin = finite.length > 0 ? q(0) : 0;
  const rawMax = finite.length > 0 ? q(1) : 1;
  const vMax = finite.length >= 10 ? q(0.9) : rawMax;
  const devs = finite.map((v) => Math.abs(v - mid)).sort((a, b) => a - b);
  const spread = (devs.length >= 10 ? devs[Math.round((devs.length - 1) * 0.9)] : devs[devs.length - 1]) || 1;
  return { diverging, mid, vMin, vMax, capped: vMax < rawMax, spread, spreadCapped: devs.length >= 10, count: finite.length };
}

/** Ramp side and position (0…1 along the heat stops from --heat-0) of a value. */
export function choroPosition(d: ChoroDomain, v: number): { readonly side: "pos" | "neg"; readonly t: number } {
  if (d.diverging) {
    const t = Math.max(-1, Math.min(1, (v - d.mid) / d.spread));
    return t >= 0 ? { side: "pos", t: 0.15 + 0.85 * t } : { side: "neg", t: 0.15 + 0.85 * -t };
  }
  return { side: "pos", t: 1 / 3 + (2 / 3) * Math.max(0, Math.min(1, (v - d.vMin) / (d.vMax - d.vMin || 1))) };
}

/** Scale-bar end and middle values with their "≤"/"≥" prefixes (as the renderer labels them). */
export function choroLegend(d: ChoroDomain): { readonly lo: number; readonly hi: number; readonly midValue: number; readonly loPrefix: string; readonly hiPrefix: string } {
  return {
    lo: d.diverging ? d.mid - d.spread : d.vMin,
    hi: d.diverging ? d.mid + d.spread : d.vMax,
    midValue: d.diverging ? d.mid : (d.vMin + d.vMax) / 2,
    loPrefix: d.diverging && d.spreadCapped ? "≤ " : "",
    hiPrefix: d.capped || (d.diverging && d.spreadCapped) ? "≥ " : "",
  };
}
