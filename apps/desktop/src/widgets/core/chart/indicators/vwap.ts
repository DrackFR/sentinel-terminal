// Session VWAP and exchange-local session keys (SPEC-0008 §4.4.4). Pure (Intl only, no DOM).

/**
 * Session VWAP of the typical price (H + L + C)/3: running Σ tp·v / Σ v, reset when the session key
 * changes. A bar with a missing H/L/C or a missing, zero or negative volume adds nothing and shows
 * the running value (NaN while Σv = 0). A bar whose session key is missing (NaN) shows NaN and
 * neither adds nor resets. A series without any volume > 0 gives all NaN.
 */
export function vwap(
  high: Float64Array,
  low: Float64Array,
  close: Float64Array,
  volume: Float64Array,
  sessionKey: Int32Array | Float64Array,
): Float64Array {
  const len = close.length;
  const out = new Float64Array(len).fill(Number.NaN);
  let key = Number.NaN;
  let pv = 0;
  let sv = 0;
  for (let i = 0; i < len; i++) {
    const s = sessionKey[i];
    if (s === undefined || s !== s) continue;
    if (s !== key) {
      key = s;
      pv = 0;
      sv = 0;
    }
    const v = volume[i] as number;
    if (v > 0 && Number.isFinite(v)) {
      const tp = ((high[i] as number) + (low[i] as number) + (close[i] as number)) / 3;
      if (Number.isFinite(tp)) {
        pv += tp * v;
        sv += v;
      }
    }
    if (sv > 0) out[i] = pv / sv;
  }
  return out;
}

const SEC_PER_DAY = 86_400;

interface DayOffsets {
  /** Offset (s, local − UTC) at the UTC day start. */
  readonly before: number;
  /** Offset at the next UTC day start. */
  readonly after: number;
  /** First UTC second at which `after` applies (only meaningful when before ≠ after). */
  readonly switchAt: number;
}

const formatters = new Map<string, Intl.DateTimeFormat>();

function formatterFor(timeZone: string): Intl.DateTimeFormat {
  let f = formatters.get(timeZone);
  if (f === undefined) {
    // Throws RangeError for an unknown zone.
    f = new Intl.DateTimeFormat("en-US", {
      timeZone,
      hourCycle: "h23",
      year: "numeric",
      month: "numeric",
      day: "numeric",
      hour: "numeric",
      minute: "numeric",
      second: "numeric",
      era: "short",
    });
    formatters.set(timeZone, f);
  }
  return f;
}

/** Offset in seconds (local wall clock − UTC) of `timeZone` at UTC second `t` (whole seconds). */
function offsetAt(f: Intl.DateTimeFormat, t: number): number {
  let y = 0;
  let mo = 1;
  let d = 1;
  let h = 0;
  let mi = 0;
  let s = 0;
  let bc = false;
  for (const p of f.formatToParts(new Date(t * 1000))) {
    switch (p.type) {
      case "year":
        y = Number(p.value);
        break;
      case "month":
        mo = Number(p.value);
        break;
      case "day":
        d = Number(p.value);
        break;
      case "hour":
        h = Number(p.value);
        break;
      case "minute":
        mi = Number(p.value);
        break;
      case "second":
        s = Number(p.value);
        break;
      case "era":
        bc = p.value.startsWith("B");
        break;
      default:
        break;
    }
  }
  const year = bc ? 1 - y : y;
  const wall = new Date(0);
  wall.setUTCFullYear(year, mo - 1, d);
  wall.setUTCHours(h, mi, s, 0);
  return Math.round(wall.getTime() / 1000) - t;
}

/**
 * Exchange-local trading date of each bar, as days since 1970-01-01 of the local calendar date.
 * `times` are UTC epoch seconds; a missing time gives NaN. `timeZone` is an IANA zone (the MIC's
 * zone); pass "UTC" for 24 h markets. The zone offset is resolved with at most two Intl lookups
 * per UTC day touched (plus a short search on days with a transition), never once per bar.
 * Throws RangeError for an unknown zone.
 */
export function sessionKeys(times: Float64Array, timeZone: string): Float64Array {
  const len = times.length;
  const out = new Float64Array(len);
  if (timeZone === "UTC" || timeZone === "Etc/UTC") {
    for (let i = 0; i < len; i++) {
      const t = times[i] as number;
      out[i] = Number.isFinite(t) ? Math.floor(t / SEC_PER_DAY) : Number.NaN;
    }
    return out;
  }
  const f = formatterFor(timeZone);
  const boundary = new Map<number, number>(); // UTC day index → offset at its 00:00 UTC
  const atBoundary = (day: number): number => {
    let o = boundary.get(day);
    if (o === undefined) {
      o = offsetAt(f, day * SEC_PER_DAY);
      boundary.set(day, o);
    }
    return o;
  };
  const days = new Map<number, DayOffsets>();
  const offsetsOf = (day: number): DayOffsets => {
    let e = days.get(day);
    if (e !== undefined) return e;
    const start = day * SEC_PER_DAY;
    const before = atBoundary(day);
    const after = atBoundary(day + 1);
    let switchAt = start + SEC_PER_DAY;
    if (before !== after) {
      // Smallest second in (start, start + day] whose offset is no longer `before`.
      let lo = start;
      let hi = start + SEC_PER_DAY;
      while (hi - lo > 1) {
        const mid = lo + Math.floor((hi - lo) / 2);
        if (offsetAt(f, mid) === before) lo = mid;
        else hi = mid;
      }
      switchAt = hi;
    }
    e = { before, after, switchAt };
    days.set(day, e);
    return e;
  };
  let lastDay = Number.NaN;
  let last: DayOffsets = { before: 0, after: 0, switchAt: 0 };
  for (let i = 0; i < len; i++) {
    const t = times[i] as number;
    if (!Number.isFinite(t)) {
      out[i] = Number.NaN;
      continue;
    }
    const sec = Math.floor(t);
    const day = Math.floor(sec / SEC_PER_DAY);
    if (day !== lastDay) {
      last = offsetsOf(day);
      lastDay = day;
    }
    const off = sec >= last.switchAt ? last.after : last.before;
    out[i] = Math.floor((sec + off) / SEC_PER_DAY);
  }
  return out;
}
