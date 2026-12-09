// THE ONE AUDITED COLOUR MODULE of the pack (SPEC-0016 §4.5; review round 3, hygiene item 7).
// Canvas and chart-engine APIs need CSS colour strings, and some fills need a token at another alpha.
// This module is the only place that parses a token value and builds a colour string; it takes token
// NAMES only (`--accent`, `--series-2`, …), reads them through the UI kit `readToken`, and never
// accepts a literal. `__tests__/pack-hygiene.test.ts` and `__tests__/structural-hygiene.test.ts`
// exempt exactly this path from the colour-literal rules; every other module must import from here.
import { readToken } from "../../../ui";

export type Rgba = readonly [number, number, number, number];
export type TokenName = `--${string}`;

/** Parses a token value (`#rrggbb`, `#rgb` or the functional rgb/rgba notation) into RGBA. */
export function parseColor(value: string): Rgba {
  const v = value.trim();
  if (v.startsWith("#")) {
    const hex = v.slice(1);
    const full = hex.length === 3 ? [...hex].map((c) => c + c).join("") : hex.slice(0, 6);
    const n = Number.parseInt(full, 16);
    if (Number.isFinite(n)) return [(n >> 16) & 255, (n >> 8) & 255, n & 255, 1];
  }
  const m = /\(([^)]*)\)/.exec(v);
  if (m !== null) {
    const parts = (m[1] ?? "").split(/[\s,/]+/).filter((s) => s !== "").map(Number);
    return [parts[0] ?? 0, parts[1] ?? 0, parts[2] ?? 0, parts[3] ?? 1];
  }
  return [0, 0, 0, 0];
}

/** The parsed colour of a token. */
export function tokenRgba(name: TokenName): Rgba {
  return parseColor(readToken(name));
}

/** CSS colour string for canvas / chart-engine APIs from a parsed token colour. */
export function cssColor(c: Rgba, alpha = c[3]): string {
  const a = Math.round(Math.max(0, Math.min(1, alpha)) * 1000) / 1000;
  return `rgba(${Math.round(c[0])}, ${Math.round(c[1])}, ${Math.round(c[2])}, ${a})`;
}

/** Token value with a different alpha (e.g. a series colour at 16% for an area fill). */
export function tokenAlpha(name: TokenName, alpha: number): string {
  return cssColor(tokenRgba(name), alpha);
}

/** Linear interpolation between two parsed colours. */
export function mix(a: Rgba, b: Rgba, t: number): Rgba {
  const k = Math.max(0, Math.min(1, t));
  return [a[0] + (b[0] - a[0]) * k, a[1] + (b[1] - a[1]) * k, a[2] + (b[2] - a[2]) * k, a[3] + (b[3] - a[3]) * k];
}
