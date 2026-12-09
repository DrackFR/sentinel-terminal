// D -> W/M resampling, the C2 fallback (SPEC-0008 §4.4.1). Pure: no DOM, no chart library.
// Missing values are NaN and stay missing: no 0, previous or neighbouring value is ever substituted.
import { allocBars, type Bars } from "./types";

export type ResampleFreq = "W" | "M";

const DAY = 86_400;

/** Day of month (1..31) of a UTC day number (days since 1970-01-01), proleptic Gregorian. */
function dayOfMonth(z: number): number {
  const zz = z + 719_468;
  const era = Math.floor(zz / 146_097);
  const doe = zz - era * 146_097;
  const yoe = Math.floor((doe - Math.floor(doe / 1460) + Math.floor(doe / 36_524) - Math.floor(doe / 146_096)) / 365);
  const doy = doe - (365 * yoe + Math.floor(yoe / 4) - Math.floor(yoe / 100));
  const mp = Math.floor((5 * doy + 2) / 153);
  return doy - Math.floor((153 * mp + 2) / 5) + 1;
}

/**
 * The period key (UTC epoch s) of a bar time.
 * W: 00:00 UTC of the Monday on or before the bar's UTC date (back `(weekday + 6) % 7` days).
 * M: 00:00 UTC of the 1st of the bar's UTC month. A non-finite `t` gives NaN.
 */
export function periodKey(t: number, freq: ResampleFreq): number {
  if (!Number.isFinite(t)) return Number.NaN;
  const day = Math.floor(t / DAY);
  if (freq === "W") {
    // 1970-01-01 was a Thursday (weekday 4, Sunday = 0).
    const weekday = (((day + 4) % 7) + 7) % 7;
    return (day - ((weekday + 6) % 7)) * DAY;
  }
  return (day - (dayOfMonth(day) - 1)) * DAY;
}

/**
 * Merges consecutive bars with the same period key into one bar (§4.4.1): open = first non-NaN
 * open, high/low = max/min of the non-NaN highs/lows, close = last non-NaN close, volume = sum of
 * the non-NaN volumes (each NaN when there is none), time = the period key, lastTime = time of
 * the last input bar merged. Throws `RangeError` unless the input times are finite and strictly
 * ascending.
 */
export function resampleBars(bars: Bars, freq: ResampleFreq): Bars {
  const n = bars.length;
  const { time, open, high, low, close, volume } = bars;
  const keys = new Float64Array(n);
  let groups = 0;
  let prevT = Number.NaN;
  for (let i = 0; i < n; i++) {
    const t = time[i] ?? Number.NaN;
    if (!Number.isFinite(t)) throw new RangeError(`resampleBars: bar ${i} has a non-finite time`);
    if (i > 0 && !(t > prevT)) throw new RangeError(`resampleBars: bar times must be strictly ascending (bar ${i})`);
    prevT = t;
    const k = periodKey(t, freq);
    keys[i] = k;
    if (i === 0 || k !== keys[i - 1]) groups++;
  }

  const out = allocBars(groups, true);
  const oT = out.time;
  const oO = out.open;
  const oH = out.high;
  const oL = out.low;
  const oC = out.close;
  const oV = out.volume;
  const oLast = out.lastTime as Float64Array;
  let g = -1;
  let curKey = Number.NaN;
  for (let i = 0; i < n; i++) {
    const k = keys[i] as number;
    if (g < 0 || k !== curKey) {
      g++;
      curKey = k;
      oT[g] = k;
    }
    const o = open[i] ?? Number.NaN;
    const h = high[i] ?? Number.NaN;
    const l = low[i] ?? Number.NaN;
    const c = close[i] ?? Number.NaN;
    const v = volume[i] ?? Number.NaN;
    if (o === o && (oO[g] as number) !== (oO[g] as number)) oO[g] = o;
    if (h === h) {
      const cur = oH[g] as number;
      if (cur !== cur || h > cur) oH[g] = h;
    }
    if (l === l) {
      const cur = oL[g] as number;
      if (cur !== cur || l < cur) oL[g] = l;
    }
    if (c === c) oC[g] = c;
    if (v === v) {
      const cur = oV[g] as number;
      oV[g] = cur !== cur ? v : cur + v;
    }
    oLast[g] = time[i] as number;
  }
  return out;
}
