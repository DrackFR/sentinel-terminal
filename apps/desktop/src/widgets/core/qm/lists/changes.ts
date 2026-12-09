// QM change helpers and missing-value rules (SPEC-0008 §4.5 "Missing values"). Pure.
// A missing value is null (or NaN / undefined on input) and is never replaced by 0.

export const MISSING_CELL = "—";

export type MaybeNumber = number | null | undefined;

/** A finite number. null, undefined, NaN and ±Infinity are missing. */
export function isPresent(v: MaybeNumber): v is number {
  return typeof v === "number" && Number.isFinite(v);
}

/** `last − ref` (`Net` with ref = prev_close); null when either is missing. */
export function computeChange(last: MaybeNumber, ref: MaybeNumber): number | null {
  return isPresent(last) && isPresent(ref) ? last - ref : null;
}

/**
 * Percent change in percent points, `(last − ref) / ref × 100`: `%` (ref = prev_close), `5D %`
 * (close_5d), `1M %` (close_1m), `YTD %` (ytd_base). null when either is missing or ref is 0.
 */
export function pctChange(last: MaybeNumber, ref: MaybeNumber): number | null {
  if (!isPresent(last) || !isPresent(ref) || ref === 0) return null;
  return ((last - ref) / Math.abs(ref)) * 100;
}

/** Reference values of one row, from `mkt.session_ref` (null when absent). */
export interface SessionRef {
  readonly prevClose: MaybeNumber;
  readonly close5d?: MaybeNumber;
  readonly close1m?: MaybeNumber;
  readonly ytdBase?: MaybeNumber;
  readonly hi52w?: MaybeNumber;
  readonly lo52w?: MaybeNumber;
}

export const netChange = (last: MaybeNumber, ref: SessionRef): number | null => computeChange(last, ref.prevClose);
export const pctDay = (last: MaybeNumber, ref: SessionRef): number | null => pctChange(last, ref.prevClose);
export const pct5d = (last: MaybeNumber, ref: SessionRef): number | null => pctChange(last, ref.close5d);
export const pct1m = (last: MaybeNumber, ref: SessionRef): number | null => pctChange(last, ref.close1m);
export const pctYtd = (last: MaybeNumber, ref: SessionRef): number | null => pctChange(last, ref.ytdBase);

/**
 * `52W range` bar position in [0, 1]: `(last − lo) / (hi − lo)`, clamped; null when any value is
 * missing or hi ≤ lo.
 */
export function rangePosition(last: MaybeNumber, lo: MaybeNumber, hi: MaybeNumber): number | null {
  if (!isPresent(last) || !isPresent(lo) || !isPresent(hi) || hi <= lo) return null;
  return Math.min(1, Math.max(0, (last - lo) / (hi - lo)));
}

export const range52w = (last: MaybeNumber, ref: SessionRef): number | null => rangePosition(last, ref.lo52w, ref.hi52w);

/** The change flash fires only when both values are present and differ. */
export function shouldFlash(oldV: MaybeNumber, newV: MaybeNumber): boolean {
  return isPresent(oldV) && isPresent(newV) && oldV !== newV;
}

/** Flash colour role: "up" / "down" when `shouldFlash`, else null. */
export function flashDirection(oldV: MaybeNumber, newV: MaybeNumber): "up" | "down" | null {
  if (!shouldFlash(oldV, newV)) return null;
  return (newV as number) > (oldV as number) ? "up" : "down";
}

/** Up/down text role of a signed change; null for 0 and missing. */
export function changeTone(change: MaybeNumber): "up" | "down" | null {
  if (!isPresent(change) || change === 0) return null;
  return change > 0 ? "up" : "down";
}

/** `format(v)` when present, else "—" (never "0"). */
export function cellText(v: MaybeNumber, format: (n: number) => string): string {
  return isPresent(v) ? format(v) : MISSING_CELL;
}
