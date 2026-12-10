// OVME model (SPEC-0021 A5): Black-Scholes-Merton against textbook values, put-call parity and IV round trips.
import { describe, expect, it } from "vitest";
import { bsm, impliedVol, normCdf, priceBounds } from "../data/bsm";

const base = { spot: 42, strike: 40, t: 0.5, r: 0.1, q: 0, sigma: 0.2 } as const;

describe("bsm", () => {
  it("matches Hull's worked example (S=42, K=40, r=10%, σ=20%, T=0.5)", () => {
    const c = bsm({ ...base, kind: "call" })!;
    const p = bsm({ ...base, kind: "put" })!;
    expect(c.price).toBeCloseTo(4.76, 2);
    expect(p.price).toBeCloseTo(0.81, 2);
    expect(c.d1).toBeCloseTo(0.7693, 4);
    expect(c.d2).toBeCloseTo(0.6278, 4);
    expect(c.delta).toBeCloseTo(0.7791, 3);
  });

  it("matches Hull's Greeks example (S=49, K=50, r=5%, σ=20%, T=0.3846)", () => {
    const g = bsm({ kind: "call", spot: 49, strike: 50, t: 0.3846, r: 0.05, q: 0, sigma: 0.2 })!;
    expect(g.price).toBeCloseTo(2.4, 1);
    expect(g.delta).toBeCloseTo(0.522, 3);
    expect(g.gamma).toBeCloseTo(0.066, 3);
    expect(g.vega * 100).toBeCloseTo(12.1, 1);
    expect(g.theta * 365).toBeCloseTo(-4.31, 2);
    expect(g.rho * 100).toBeCloseTo(8.91, 2);
  });

  it("keeps put-call parity with a dividend yield", () => {
    const i = { spot: 100, strike: 95, t: 0.75, r: 0.04, q: 0.02, sigma: 0.3 };
    const c = bsm({ ...i, kind: "call" })!;
    const p = bsm({ ...i, kind: "put" })!;
    expect(c.price - p.price).toBeCloseTo(100 * Math.exp(-0.02 * 0.75) - 95 * Math.exp(-0.04 * 0.75), 10);
    expect(c.delta - p.delta).toBeCloseTo(Math.exp(-0.02 * 0.75), 10);
  });

  it("refuses inputs outside the model", () => {
    expect(bsm({ ...base, kind: "call", t: 0 })).toBeNull();
    expect(bsm({ ...base, kind: "call", sigma: -0.1 })).toBeNull();
    expect(bsm({ ...base, kind: "call", spot: Number.NaN })).toBeNull();
  });

  it("solves the implied volatility back", () => {
    for (const kind of ["call", "put"] as const) {
      for (const sigma of [0.05, 0.2, 0.65, 1.5]) {
        const i = { kind, spot: 100, strike: 110, t: 0.25, r: 0.03, q: 0.01 };
        const price = bsm({ ...i, sigma })!.price;
        expect(impliedVol(price, i)).toBeCloseTo(sigma, 6);
      }
    }
  });

  it("has no implied volatility outside the no-arbitrage bounds", () => {
    const i = { kind: "call" as const, spot: 100, strike: 90, t: 0.5, r: 0.05, q: 0 };
    const { lo, hi } = priceBounds(i);
    expect(impliedVol(lo - 0.01, i)).toBeNull();
    expect(impliedVol(hi + 1, i)).toBeNull();
    expect(impliedVol(Number.NaN, i)).toBeNull();
  });

  it("has a symmetric normal CDF", () => {
    expect(normCdf(0)).toBeCloseTo(0.5, 7);
    expect(normCdf(1.96)).toBeCloseTo(0.975, 4);
    expect(normCdf(-1.5) + normCdf(1.5)).toBeCloseTo(1, 7);
  });
});
