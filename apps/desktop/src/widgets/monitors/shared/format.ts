// Pack-only formatting (SPEC-0021 §4.1): exchange-time helpers and instrument precision. Everything else
// comes from the ui kit's format.ts (U+2212 minus, "—" for null).
import { DASH, fmtNumber } from "../../../ui/format";

const partsCache = new Map<string, Intl.DateTimeFormat>();

function parts(tz: string, ms: number): { y: string; mo: string; d: string; h: string; mi: string } | null {
  let f = partsCache.get(tz);
  if (f === undefined) {
    try {
      f = new Intl.DateTimeFormat("en-US", {
        timeZone: tz,
        year: "numeric",
        month: "2-digit",
        day: "2-digit",
        hour: "2-digit",
        minute: "2-digit",
        hourCycle: "h23",
      });
    } catch {
      return null;
    }
    partsCache.set(tz, f);
  }
  const out: Record<string, string> = {};
  for (const p of f.formatToParts(new Date(ms))) out[p.type] = p.value;
  const { year, month, day, hour, minute } = out;
  if (year === undefined || month === undefined || day === undefined || hour === undefined || minute === undefined) return null;
  return { y: year, mo: month, d: day, h: hour, mi: minute };
}

/** `HH:MM` in the exchange zone when `ms` is today there (relative to `nowMs`), else `MM/DD`; "—" when unknown. */
export function exchangeTime(ms: number | null, tz: string, nowMs: number): string {
  if (ms === null || !Number.isFinite(ms)) return DASH;
  const at = parts(tz, ms);
  const now = parts(tz, nowMs);
  if (at === null || now === null) return DASH;
  const today = at.y === now.y && at.mo === now.mo && at.d === now.d;
  return today ? `${at.h}:${at.mi}` : `${at.mo}/${at.d}`;
}

/** Index levels: 2 dp, grouped. */
export function fmtLevel(v: number | null): string {
  return fmtNumber(v, { dp: 2 });
}

/** A fraction as a percentage with `dp` decimals (`0.1534` → `15.3%`), "—" when missing. */
export function fmtFractionPct(v: number | null, dp = 1): string {
  return v === null || !Number.isFinite(v) ? DASH : `${fmtNumber(v * 100, { dp })}%`;
}

/** `last / base − 1` as a fraction, or null when either side is missing or the base is 0. */
export function ratioChange(last: number | null, base: number | null): number | null {
  if (last === null || base === null || !Number.isFinite(last) || !Number.isFinite(base) || base === 0) return null;
  return last / base - 1;
}
