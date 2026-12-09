// Number, date and change formatting (SPEC-0020 §4.12). Locale en-US, U+2212 minus, "—" for missing.
import type { Tone } from "./types";

export const MINUS = "\u2212";
export const DASH = "\u2014";

const isNum = (v: number | null | undefined): v is number => typeof v === "number" && Number.isFinite(v);

/** Fraction digits clamped to the engine's legal 0..100 (toFixed / Intl throw outside it); NaN → 2. */
const clampDp = (d: number): number => (Number.isFinite(d) ? Math.min(100, Math.max(0, Math.trunc(d))) : 2);

const fmtCache = new Map<string, Intl.NumberFormat>();
function nf(dp: number): Intl.NumberFormat {
  const key = String(dp);
  let f = fmtCache.get(key);
  if (f === undefined) {
    f = new Intl.NumberFormat("en-US", { minimumFractionDigits: dp, maximumFractionDigits: dp });
    fmtCache.set(key, f);
  }
  return f;
}

function signed(text: string, negative: boolean): string {
  return negative ? `${MINUS}${text}` : text;
}

/** Grouped number; `compact` delegates to fmtCompact. */
export function fmtNumber(v: number | null | undefined, o: { dp?: number; compact?: boolean } = {}): string {
  if (!isNum(v)) return DASH;
  if (o.compact === true) return fmtCompact(v);
  const dp = clampDp(o.dp ?? 2);
  const shown = Number(v.toFixed(dp));
  return signed(nf(dp).format(Math.abs(shown)), shown < 0);
}

export function fmtPct(v: number | null | undefined, dp = 2): string {
  return isNum(v) ? `${fmtNumber(v, { dp })}%` : DASH;
}

/** Explicit sign: "+1.20", "−1.20", "0.00". */
export function fmtSigned(v: number | null | undefined, digits = 2): string {
  if (!isNum(v)) return DASH;
  const dp = clampDp(digits);
  const shown = Number(v.toFixed(dp));
  const body = nf(dp).format(Math.abs(shown));
  return shown > 0 ? `+${body}` : signed(body, shown < 0);
}

/** 1.2K / 3.4M / 5.6B / 7.8T. */
export function fmtCompact(v: number | null | undefined): string {
  if (!isNum(v)) return DASH;
  const a = Math.abs(v);
  const units: [number, string][] = [
    [1e12, "T"],
    [1e9, "B"],
    [1e6, "M"],
    [1e3, "K"],
  ];
  for (const [n, u] of units) {
    if (a >= n) return signed(`${nf(1).format(a / n)}${u}`, v < 0);
  }
  return fmtNumber(v, { dp: 0 });
}

const pad = (n: number): string => String(n).padStart(2, "0");

/** UTC rendering: "2026-12-07", "15:45:01" or "2026-12-07 15:45:01 UTC". */
export function fmtDate(iso: string | null | undefined, mode: "date" | "time" | "datetime"): string {
  if (iso === null || iso === undefined) return DASH;
  const t = Date.parse(iso);
  if (!Number.isFinite(t)) return DASH;
  const d = new Date(t);
  const date = `${d.getUTCFullYear()}-${pad(d.getUTCMonth() + 1)}-${pad(d.getUTCDate())}`;
  const time = `${pad(d.getUTCHours())}:${pad(d.getUTCMinutes())}:${pad(d.getUTCSeconds())}`;
  return mode === "date" ? date : mode === "time" ? time : `${date} ${time} UTC`;
}

export function toneOf(v: number | null | undefined): Tone {
  if (!isNum(v) || v === 0) return "neutral";
  return v > 0 ? "up" : "down";
}

/** 4 decimals below 1 in absolute value, else 2 (null → 2). */
export function priceDigits(last: number | null | undefined): 2 | 4 {
  return isNum(last) && Math.abs(last) < 1 ? 4 : 2;
}

export function changeOf(last: number | null | undefined, prev: number | null | undefined): { chg: number | null; pct: number | null } {
  if (!isNum(last) || !isNum(prev)) return { chg: null, pct: null };
  const chg = last - prev;
  return { chg, pct: prev === 0 ? null : (chg / prev) * 100 };
}

export interface ChangeText {
  readonly abs: string;
  readonly pct: string;
  readonly dir: "up" | "down" | "flat" | null;
  readonly tone: Tone;
}

function figure(v: number | null | undefined, digits: number, suffix: string): { text: string; sign: number | null } {
  if (!isNum(v)) return { text: DASH, sign: null };
  const d = clampDp(digits);
  const shown = Number(v.toFixed(d));
  const body = `${fmtNumber(Math.abs(shown), { dp: d })}${suffix}`;
  const sign = Math.sign(shown);
  return { text: sign > 0 ? `+${body}` : sign < 0 ? `${MINUS}${body}` : body, sign };
}

export function formatChange(
  chg: number | null | undefined,
  pct: number | null | undefined,
  o: { digits?: number; pctDigits?: number } = {},
): ChangeText {
  const a = figure(chg, o.digits ?? 2, "");
  const p = figure(pct, o.pctDigits ?? 2, "%");
  let dir: ChangeText["dir"];
  if (a.sign === null && p.sign === null) dir = null;
  else {
    const s = a.sign !== null && a.sign !== 0 ? a.sign : (p.sign ?? 0);
    dir = s > 0 ? "up" : s < 0 ? "down" : "flat";
  }
  return { abs: a.text, pct: p.text, dir, tone: dir === "up" ? "up" : dir === "down" ? "down" : "neutral" };
}
