// Numeric helpers shared by the sample-app demo generators (SPEC-0016 §4.13): statistics,
// rolling windows, synthetic price paths and a Gaussian KDE. Pure functions; randomness only
// through the caller's seeded `Rng`.
import { type Rng, normal } from "../prng";

export function mean(xs: readonly number[]): number {
  let s = 0;
  let n = 0;
  for (const x of xs)
    if (Number.isFinite(x)) {
      s += x;
      n += 1;
    }
  return n > 0 ? s / n : Number.NaN;
}

/** Sample standard deviation (n − 1). */
export function std(xs: readonly number[]): number {
  const m = mean(xs);
  let s = 0;
  let n = 0;
  for (const x of xs)
    if (Number.isFinite(x)) {
      s += (x - m) ** 2;
      n += 1;
    }
  return n > 1 ? Math.sqrt(s / (n - 1)) : Number.NaN;
}

export function quantile(xs: readonly number[], q: number): number {
  const s = xs.filter((x) => Number.isFinite(x)).sort((a, b) => a - b);
  if (s.length === 0) return Number.NaN;
  const pos = (s.length - 1) * q;
  const lo = Math.floor(pos);
  const hi = Math.ceil(pos);
  return (s[lo] ?? 0) + ((s[hi] ?? 0) - (s[lo] ?? 0)) * (pos - lo);
}

export const median = (xs: readonly number[]): number => quantile(xs, 0.5);

/** Cross-sectional z-scores (NaN-safe); constant input → zeros. */
export function zscores(xs: readonly number[]): number[] {
  const m = mean(xs);
  const s = std(xs);
  return xs.map((x) => (Number.isFinite(x) && s > 0 ? (x - m) / s : 0));
}

/** Z-scores within groups (e.g. by sector). */
export function zscoresBy(xs: readonly number[], groups: readonly string[]): number[] {
  const out = new Array<number>(xs.length).fill(0);
  for (const g of new Set(groups)) {
    const idx = groups.flatMap((v, i) => (v === g ? [i] : []));
    const z = zscores(idx.map((i) => xs[i] ?? Number.NaN));
    idx.forEach((i, k) => (out[i] = z[k] ?? 0));
  }
  return out;
}

/** Simple moving average (NaN until the window is full). */
export function sma(xs: readonly number[], n: number): number[] {
  const out: number[] = [];
  let s = 0;
  for (let i = 0; i < xs.length; i += 1) {
    s += xs[i] ?? 0;
    if (i >= n) s -= xs[i - n] ?? 0;
    out.push(i >= n - 1 ? s / n : Number.NaN);
  }
  return out;
}

/** Rolling sample standard deviation (NaN until the window is full). */
export function rollingStd(xs: readonly number[], n: number): number[] {
  return xs.map((_, i) => (i >= n - 1 ? std(xs.slice(i - n + 1, i + 1)) : Number.NaN));
}

/** Exponential moving average seeded with the first value. */
export function ema(xs: readonly number[], n: number): number[] {
  const k = 2 / (n + 1);
  const out: number[] = [];
  let e = Number.NaN;
  for (const x of xs) {
    e = Number.isFinite(e) ? x * k + e * (1 - k) : x;
    out.push(e);
  }
  return out;
}

/** Wilder RSI (NaN for the first `n` points). */
export function rsi(close: readonly number[], n: number): number[] {
  const out: number[] = [Number.NaN];
  let gain = 0;
  let loss = 0;
  for (let i = 1; i < close.length; i += 1) {
    const ch = (close[i] ?? 0) - (close[i - 1] ?? 0);
    const g = Math.max(0, ch);
    const l = Math.max(0, -ch);
    if (i <= n) {
      gain += g / n;
      loss += l / n;
      out.push(i === n ? 100 - 100 / (1 + gain / (loss || 1e-12)) : Number.NaN);
    } else {
      gain = (gain * (n - 1) + g) / n;
      loss = (loss * (n - 1) + l) / n;
      out.push(100 - 100 / (1 + gain / (loss || 1e-12)));
    }
  }
  return out;
}

/** Correlated daily log-returns → price path (GBM), with optional common factor shocks. */
export function gbmPath(rng: Rng, n: number, o: { s0: number; mu: number; sigma: number; dt: number; factor?: readonly number[]; beta?: number }): number[] {
  const out: number[] = [];
  let p = o.s0;
  const idio = o.factor !== undefined ? Math.sqrt(Math.max(0.05, 1 - (o.beta ?? 1) ** 2 * 0.35)) : 1;
  for (let i = 0; i < n; i += 1) {
    if (i > 0) {
      const common = o.factor !== undefined ? (o.beta ?? 1) * (o.factor[i] ?? 0) * Math.sqrt(0.35) : 0;
      const shock = common + idio * normal(rng);
      p *= Math.exp((o.mu - (o.sigma * o.sigma) / 2) * o.dt + o.sigma * Math.sqrt(o.dt) * shock);
    }
    out.push(p);
  }
  return out;
}

/** Gaussian kernel density on a fixed grid with Scott's bandwidth (n^(−1/5) · σ). */
export function kde(samples: readonly number[], grid: readonly number[]): number[] {
  const xs = samples.filter((x) => Number.isFinite(x));
  const s = std(xs);
  const h = Math.max(1e-6, (Number.isFinite(s) && s > 0 ? s : 0.01) * xs.length ** -0.2);
  const k = 1 / (xs.length * h * Math.sqrt(2 * Math.PI));
  return grid.map((g) => {
    let acc = 0;
    for (const x of xs) acc += Math.exp(-0.5 * ((g - x) / h) ** 2);
    return acc * k;
  });
}

/** Evenly spaced grid of `n` points over [lo, hi]. */
export function linspace(lo: number, hi: number, n: number): number[] {
  return Array.from({ length: n }, (_, i) => lo + ((hi - lo) * i) / Math.max(1, n - 1));
}

/** Integer hash of a string (FNV-1a 32) for deterministic param-dependent seed offsets. */
export function seedOf(text: string): number {
  let h = 0x811c9dc5;
  for (let i = 0; i < text.length; i += 1) {
    h ^= text.charCodeAt(i);
    h = Math.imul(h, 0x01000193) >>> 0;
  }
  return h;
}

/** Fridays (weekly bars) between two ISO dates inclusive, as epoch-ms. */
export function fridays(days: readonly number[]): number[] {
  return days.filter((t) => new Date(t).getUTCDay() === 5);
}

export const isoDate = (ms: number): string => new Date(ms).toISOString().slice(0, 10);

/** Score 1–99 from a z-score: 50 + 20·z, clamped (bell-shaped across a universe). */
export const scoreOf = (z: number): number => Math.round(Math.max(1, Math.min(99, 50 + 20 * z)) * 10) / 10;
