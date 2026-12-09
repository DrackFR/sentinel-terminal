// SPEC-0008 §4.4.4 "Parity fixture" / §7 "Indicator parity (A2)". The expected values come from the
// stored fixture only; they are never regenerated from the code under test.
// fs is loaded dynamically so the project does not need Node type declarations.
import { describe, expect, it } from "vitest";
import { bollinger, stdevPop } from "../chart/indicators/bb";
import { ema } from "../chart/indicators/ema";
import { macd } from "../chart/indicators/macd";
import { rsi } from "../chart/indicators/rsi";
import { sma } from "../chart/indicators/sma";

interface Fs {
  readFileSync(p: URL, enc: string): string;
}
const fsName = "node:fs";
const fs = (await import(/* @vite-ignore */ fsName)) as Fs;

type Col = (number | null)[];
interface Inputs {
  open: Col;
  high: Col;
  low: Col;
  close: Col;
  volume: Col;
}
interface Case {
  fn: string;
  args: Record<string, number>;
  out: Record<string, Col>;
}
interface Golden {
  provenance: Record<string, string>;
  series: Record<string, { inputs: Inputs; cases: Case[] }>;
}

const golden = JSON.parse(fs.readFileSync(new URL("./fixtures/indicator-golden.v1.json", import.meta.url), "utf-8")) as Golden;

const print = (s: string): void => {
  (globalThis as unknown as { process: { stdout: { write(x: string): boolean } } }).process.stdout.write(s);
};

// ---- Input generator, written from the §4.4.4 text ----

function rng(seed: number): () => number {
  let s = seed;
  return () => {
    s = (s * 48271) % 2147483647;
    return s / 2147483647;
  };
}

function walk(n: number, seed: number, start = 30): Inputs {
  const r = rng(seed);
  const out: Inputs = { open: [], high: [], low: [], close: [], volume: [] };
  let c = start;
  for (let i = 0; i < n; i++) {
    const o = c * (1 + (r() - 0.5) * 0.02);
    c = Math.max(1, o * (1 + (r() - 0.5) * 0.05));
    const hi = Math.max(o, c) * (1 + r() * 0.015);
    const lo = Math.min(o, c) * (1 - r() * 0.015);
    out.open.push(+o.toFixed(2));
    out.close.push(+c.toFixed(2));
    out.high.push(+hi.toFixed(2));
    out.low.push(+lo.toFixed(2));
    const base = 1e6 * (0.4 + r() * 1.2);
    out.volume.push(Math.round(base * (r() < 0.05 ? 4 : 1)));
  }
  return out;
}

const FIELDS = ["open", "high", "low", "close", "volume"] as const;

function holed(): Inputs {
  const s = walk(140, 7, 12);
  for (const i of [3, 41, 42, 97]) for (const f of FIELDS) s[f][i] = null;
  for (let i = 60; i <= 79; i++) {
    s.open[i] = s.high[i] = s.low[i] = s.close[i] = 13;
    s.volume[i] = 500000;
  }
  for (let i = 80; i <= 99; i++) {
    if (i === 97) continue;
    const x = 13 + (i - 79) * 0.1;
    s.open[i] = s.high[i] = s.low[i] = x;
    s.close[i] = +x.toFixed(2);
  }
  return s;
}

function volgap(): Inputs {
  const s = walk(160, 99, 20);
  for (const i of [5, 30, 31, 77, 120]) s.volume[i] = null;
  for (const i of [50, 90]) {
    s.high[i] = null;
    s.low[i] = null;
  }
  return s;
}

const GENERATED: Record<string, Inputs> = { walk: walk(320, 20261110), holed: holed(), volgap: volgap() };

const WANTED = [
  "sma {\"n\":5}",
  "sma {\"n\":20}",
  "sma {\"n\":50}",
  "sma {\"n\":200}",
  "ema {\"n\":9}",
  "ema {\"n\":21}",
  "ema {\"n\":200}",
  "rsi {\"n\":2}",
  "rsi {\"n\":14}",
  "stdev {\"n\":20}",
  "bollinger {\"n\":20,\"k\":2}",
  "macd {\"fast\":12,\"slow\":26,\"sig\":9}",
];

function toF64(col: Col): Float64Array {
  return Float64Array.from(col, (v) => (v === null ? Number.NaN : v));
}

function run(c: Case, close: Float64Array): Record<string, Float64Array> {
  const a = (k: string): number => c.args[k] as number;
  switch (c.fn) {
    case "sma":
      return { v: sma(close, a("n")) };
    case "ema":
      return { v: ema(close, a("n")) };
    case "rsi":
      return { v: rsi(close, a("n")) };
    case "stdev":
      return { v: stdevPop(close, a("n")) };
    case "bollinger": {
      const b = bollinger(close, a("n"), a("k"));
      return { mid: b.mid, upper: b.upper, lower: b.lower };
    }
    case "macd": {
      const m = macd(close, a("fast"), a("slow"), a("sig"));
      return { macd: m.macd, signal: m.signal, hist: m.hist };
    }
    default:
      throw new Error(`unexpected case ${c.fn}`);
  }
}

describe("indicator parity fixture (§4.4.4)", () => {
  it("carries the provenance header", () => {
    const p = golden.provenance;
    expect(p["source"]).toBe("PersonalBB (owner's earlier project)");
    expect(p["path"]).toBe("apps/desktop/tests/fixtures/indicator-golden.json");
    expect(p["commit"]).toBe("e54af688");
    expect(p["source_sha256"]).toBe("df0130e6c514624104d50bcd1514e99db44884759bb2bd3c75e5a83b39f0817a");
    expect(p["class"]).toBe("parity");
    expect(p["note"]).toBe(
      "not an independent reference; conventions re-derived independently by the Architect, worst relative error 8.9e-15",
    );
    expect(Number.isNaN(Date.parse(p["extracted_utc"] as string))).toBe(false);
  });

  it("holds exactly the walk/holed/volgap series and the 12 cases each", () => {
    expect(Object.keys(golden.series)).toEqual(["walk", "holed", "volgap"]);
    for (const s of Object.values(golden.series))
      expect(s.cases.map((c) => `${c.fn} ${JSON.stringify(c.args)}`)).toEqual(WANTED);
  });

  it("the regenerated inputs equal the stored inputs", () => {
    for (const [name, s] of Object.entries(golden.series)) {
      const gen = GENERATED[name] as Inputs;
      for (const f of FIELDS) expect(gen[f], `${name}.${f}`).toEqual(s.inputs[f]);
    }
  });

  it("every stored output matches (null <-> NaN exact, else 1e-9 relative)", () => {
    let compared = 0;
    let nonNull = 0;
    let worst = 0;
    const failures: string[] = [];
    for (const [name, s] of Object.entries(golden.series)) {
      const close = toF64(s.inputs.close);
      for (const c of s.cases) {
        const got = run(c, close);
        for (const [key, exp] of Object.entries(c.out)) {
          const g = got[key];
          if (g === undefined || g.length !== exp.length) {
            failures.push(`${name} ${c.fn} ${key}: length`);
            continue;
          }
          exp.forEach((e, i) => {
            const v = g[i] as number;
            compared++;
            if (e === null) {
              if (!Number.isNaN(v)) failures.push(`${name} ${c.fn}${JSON.stringify(c.args)} ${key}[${i}]: expected null, got ${v}`);
              return;
            }
            nonNull++;
            const err = Math.abs(v - e);
            const rel = err / Math.max(1, Math.abs(e));
            if (!(err <= 1e-9 * Math.max(1, Math.abs(e))))
              failures.push(`${name} ${c.fn}${JSON.stringify(c.args)} ${key}[${i}]: expected ${e}, got ${v}`);
            else if (rel > worst) worst = rel;
          });
        }
      }
    }
    print(`indicator parity: ${compared} values compared (${nonNull} non-null), worst relative error ${worst.toExponential(2)}\n`);
    expect(failures.slice(0, 20)).toEqual([]);
    expect(compared).toBeGreaterThan(7000);
  });
});
