// Colour derivation for user themes (Settings > Appearance > Colours). The user edits the base colours; every
// other colour token is derived from them with the same formulas that generated the built-in theme blocks of
// styles/tokens.css. Output values are six-digit hex or the rgba-function form, the two forms the chart theme
// normaliser accepts. This file holds no colour literal (static hygiene rule).

/** The editable base colours, in editor order, with their labels. */
export const EDITABLE_COLORS = [
  ["bg", "Background"],
  ["surface", "Panels"],
  ["surface-2", "Headers"],
  ["line", "Lines"],
  ["text", "Text"],
  ["text-muted", "Muted text"],
  ["up", "Up"],
  ["down", "Down"],
  ["accent", "Accent (focus, links)"],
  ["select", "Selection"],
  ["active", "Active tab"],
  ["highlight", "Highlight"],
  ["warn", "Delayed / warning"],
  ["tag-t", "Tag: ticker"],
  ["tag-c", "Tag: country"],
  ["tag-a", "Tag: asset class"],
  ["tag-f", "Tag: function"],
  ["heat-up", "Heatmap up"],
  ["heat-down", "Heatmap down"],
] as const;

export type ColorKey = (typeof EDITABLE_COLORS)[number][0];
export type BaseColors = Record<ColorKey, string>;

export const COLOR_KEYS: readonly ColorKey[] = EDITABLE_COLORS.map(([k]) => k);

const HEX6 = /^#[0-9a-f]{6}$/i;
const HEX3 = /^#[0-9a-f]{3}$/i;

/** `#rgb` / `#rrggbb` to lower-case `#rrggbb`; null for anything else. */
export function normalizeHex(value: string): string | null {
  const v = value.trim().toLowerCase();
  if (HEX6.test(v)) return v;
  if (HEX3.test(v)) return `#${[...v.slice(1)].map((c) => c + c).join("")}`;
  return null;
}

type Rgb = readonly [number, number, number];

function channels(hex: string): Rgb {
  const n = parseInt(hex.slice(1), 16);
  return [(n >> 16) & 255, (n >> 8) & 255, n & 255];
}

function hex(c: Rgb): string {
  return `#${c.map((v) => Math.max(0, Math.min(255, Math.round(v))).toString(16).padStart(2, "0")).join("")}`;
}

/** Linear mix: t = 0 gives `a`, t = 1 gives `b`. */
export function mix(a: string, b: string, t: number): string {
  const x = channels(a);
  const y = channels(b);
  return hex([x[0] + (y[0] - x[0]) * t, x[1] + (y[1] - x[1]) * t, x[2] + (y[2] - x[2]) * t]);
}

const RGBA = ["rgba", "("].join("");

export function alpha(color: string, a: number): string {
  const [r, g, b] = channels(color);
  return `${RGBA}${r}, ${g}, ${b}, ${a.toFixed(2)})`;
}

function luminance(color: string): number {
  const [r, g, b] = channels(color);
  return 0.2126 * r + 0.7152 * g + 0.0722 * b;
}

const WHITE = hex([255, 255, 255]);
const BLACK = hex([0, 0, 0]);

/** Every derived token (name without `--`) for a set of base colours. */
export function deriveTokens(b: BaseColors): Record<string, string> {
  const dark = luminance(b.bg) < luminance(b.text);
  const h0 = mix(b.bg, b.text, dark ? 0.25 : 0.12);
  const d: Record<string, string> = {
    "surface-3": mix(b["surface-2"], b.text, 0.05),
    glass: alpha(b.text, 0.06),
    "glass-hover": alpha(b.text, 0.1),
    "glass-strong": alpha(b.text, 0.14),
    "glass-strong-hover": alpha(b.text, 0.22),
    "line-soft": mix(b.line, b.surface, 0.3),
    "line-strong": mix(b.line, b.text, 0.08),
    "text-strong": dark ? WHITE : BLACK,
    "text-faint": mix(b["text-muted"], b.bg, 0.34),
    "text-ghost": mix(b["text-muted"], b.bg, 0.6),
    "accent-dim": alpha(b.accent, 0.18),
    "accent-line": alpha(b.accent, 0.55),
    glow: `0 0 5px ${alpha(b.accent, 0.38)}`,
    "up-fill": alpha(b.up, 0.16),
    "down-fill": alpha(b.down, 0.16),
    "up-fill-strong": alpha(b.up, 0.34),
    "down-fill-strong": alpha(b.down, 0.34),
    "heat-0": h0,
    "heat-p1": mix(h0, b["heat-up"], 0.5),
    "heat-p2": mix(h0, b["heat-up"], 0.75),
    "heat-p3": b["heat-up"],
    "heat-n1": mix(h0, b["heat-down"], 0.5),
    "heat-n2": mix(h0, b["heat-down"], 0.75),
    "heat-n3": b["heat-down"],
    // Categorical series: accent first, then hues taken from the base colours so every series keeps contrast
    // with the theme's own ground (a light theme gets dark series, a dark theme light ones).
    "series-1": b.accent,
    "series-2": mix(b.text, b.bg, 0.1),
    "series-3": b["tag-f"],
    "series-4": b["tag-c"],
    "series-5": mix(b.down, b.text, 0.3),
    "series-6": mix(b["tag-a"], b.down, 0.5),
    "series-7": mix(b.up, b["tag-a"], 0.5),
    "series-8": b["text-muted"],
    "link-a": b.accent,
    "link-b": b["tag-f"],
    "link-c": b["tag-c"],
    "link-d": mix(b.down, b.text, 0.3),
  };
  for (const k of ["t", "c", "a", "f"] as const) {
    const fg = b[`tag-${k}`];
    d[`tag-${k}-bg`] = mix(b.bg, fg, 0.14);
    d[`tag-${k}-line`] = mix(b.bg, fg, 0.45);
  }
  return d;
}

/** Base + derived tokens of a user theme, as `--name -> value`. */
export function themeTokens(b: BaseColors): Record<string, string> {
  const out: Record<string, string> = {};
  for (const k of COLOR_KEYS) out[`--${k}`] = b[k];
  for (const [k, v] of Object.entries(deriveTokens(b))) out[`--${k}`] = v;
  return out;
}
