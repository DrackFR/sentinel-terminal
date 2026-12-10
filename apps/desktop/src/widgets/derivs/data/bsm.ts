// Black-Scholes-Merton pricing, Greeks and implied volatility (OVME, SPEC-0021 A5). Pure: no DOM, no I/O.
// European exercise, continuous rates: `r` risk-free, `q` dividend (or foreign) yield, both as fractions per year;
// `t` years to expiry; `sigma` annual volatility (fraction).

export type OptionKind = "call" | "put";

export interface BsmInputs {
  readonly kind: OptionKind;
  readonly spot: number;
  readonly strike: number;
  readonly t: number;
  readonly r: number;
  readonly q: number;
  readonly sigma: number;
}

export interface BsmResult {
  readonly price: number;
  /** ∂V/∂S. */
  readonly delta: number;
  /** ∂²V/∂S². */
  readonly gamma: number;
  /** ∂V/∂σ per 1 volatility point (0.01). */
  readonly vega: number;
  /** ∂V/∂t per calendar day (negative = decay). */
  readonly theta: number;
  /** ∂V/∂r per 1 percentage point (0.01). */
  readonly rho: number;
  readonly d1: number;
  readonly d2: number;
}

/** Standard normal density. */
export function normPdf(x: number): number {
  return Math.exp(-0.5 * x * x) / Math.sqrt(2 * Math.PI);
}

/** Standard normal CDF through the complementary error function (fractional error < 1.2e-7). */
export function normCdf(x: number): number {
  return 0.5 * erfc(-x / Math.SQRT2);
}

/** Complementary error function (Numerical Recipes `erfcc`, fractional error < 1.2e-7). */
function erfc(x: number): number {
  const z = Math.abs(x);
  const t = 1 / (1 + 0.5 * z);
  const r =
    t *
    Math.exp(
      -z * z -
        1.26551223 +
        t * (1.00002368 + t * (0.37409196 + t * (0.09678418 + t * (-0.18628806 + t * (0.27886807 + t * (-1.13520398 + t * (1.48851587 + t * (-0.82215223 + t * 0.17087277)))))))),
    );
  return x >= 0 ? r : 2 - r;
}

function valid(i: BsmInputs): boolean {
  return [i.spot, i.strike, i.t, i.r, i.q, i.sigma].every(Number.isFinite) && i.spot > 0 && i.strike > 0 && i.t > 0 && i.sigma > 0;
}

/** Price and Greeks; null for an input outside the model (non-positive spot, strike, time or volatility). */
export function bsm(i: BsmInputs): BsmResult | null {
  if (!valid(i)) return null;
  const { spot: s, strike: k, t, r, q, sigma } = i;
  const sq = Math.sqrt(t);
  const d1 = (Math.log(s / k) + (r - q + 0.5 * sigma * sigma) * t) / (sigma * sq);
  const d2 = d1 - sigma * sq;
  const dq = Math.exp(-q * t);
  const dr = Math.exp(-r * t);
  const pdf = normPdf(d1);
  const gamma = (dq * pdf) / (s * sigma * sq);
  const vega = (s * dq * pdf * sq) / 100;
  if (i.kind === "call") {
    const nd1 = normCdf(d1);
    const nd2 = normCdf(d2);
    const thetaYear = (-s * dq * pdf * sigma) / (2 * sq) - r * k * dr * nd2 + q * s * dq * nd1;
    return { price: s * dq * nd1 - k * dr * nd2, delta: dq * nd1, gamma, vega, theta: thetaYear / 365, rho: (k * t * dr * nd2) / 100, d1, d2 };
  }
  const nmd1 = normCdf(-d1);
  const nmd2 = normCdf(-d2);
  const thetaYear = (-s * dq * pdf * sigma) / (2 * sq) + r * k * dr * nmd2 - q * s * dq * nmd1;
  return { price: k * dr * nmd2 - s * dq * nmd1, delta: -dq * nmd1, gamma, vega, theta: thetaYear / 365, rho: (-k * t * dr * nmd2) / 100, d1, d2 };
}

/** No-arbitrage bounds of a European price. */
export function priceBounds(i: Omit<BsmInputs, "sigma">): { readonly lo: number; readonly hi: number } {
  const dq = Math.exp(-i.q * i.t);
  const dr = Math.exp(-i.r * i.t);
  return i.kind === "call"
    ? { lo: Math.max(0, i.spot * dq - i.strike * dr), hi: i.spot * dq }
    : { lo: Math.max(0, i.strike * dr - i.spot * dq), hi: i.strike * dr };
}

/**
 * Implied volatility of `price`: Newton steps on vega, falling back to bisection on [1e-4, 5]. Null when the price
 * is outside the no-arbitrage bounds (no volatility reproduces it) or the inputs are invalid.
 */
export function impliedVol(price: number, i: Omit<BsmInputs, "sigma">, tol = 1e-8): number | null {
  if (!Number.isFinite(price) || !(i.spot > 0 && i.strike > 0 && i.t > 0)) return null;
  const { lo, hi } = priceBounds(i);
  if (price <= lo || price >= hi) return null;
  const f = (sigma: number): number => (bsm({ ...i, sigma })?.price ?? Number.NaN) - price;
  let a = 1e-4;
  let b = 5;
  if (f(a) > 0 || f(b) < 0) return null;
  let sigma = 0.3;
  for (let n = 0; n < 100; n += 1) {
    const res = bsm({ ...i, sigma });
    if (res === null) break;
    const diff = res.price - price;
    if (Math.abs(diff) < tol) return sigma;
    if (diff > 0) b = Math.min(b, sigma);
    else a = Math.max(a, sigma);
    const vega = res.vega * 100;
    let next = vega > 1e-12 ? sigma - diff / vega : Number.NaN;
    if (!(next > a && next < b)) next = (a + b) / 2;
    sigma = next;
  }
  return Math.abs(f(sigma)) < 1e-6 ? sigma : null;
}

/** Years between two instants (calendar, ACT/365). */
export function yearsBetween(fromMs: number, toMs: number): number {
  return (toMs - fromMs) / (365 * 86_400_000);
}
