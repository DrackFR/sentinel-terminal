import { describe, expect, it } from "vitest";
import { allocBars } from "../chart/core/types";
import { decodeOhlcv, decodeQuoteRows, decodeRows, encodeOhlcv, encodeQuotes, encodeRows, readSchema } from "../data/arrow";
import {
  DATASET_SCHEMAS,
  SNAPSHOT_FIELDS,
  decodeEps,
  decodeProfile,
  decodeRatings,
  decodeSessionRef,
  decodeSnapshot,
  figiListKey,
  snapshotByField,
} from "../data/datasets";
import type { CoreDatasetId } from "../data/datasets";
import { DEMO_QM_LIST, DEMO_SECURITIES, FIGI_RE, demoSecurityBySymbol } from "../data/demo-securities";
import { BYOK_FUNDAMENTALS_SOURCE, demoDaily, demoDataset, demoOhlcvBars, demoQuote } from "../data/fixtures";
import { fnv1a32, mulberry32, seedFor } from "../data/rng";
import { DEMO_INSTANT_ISO, DEMO_INSTANT_MS } from "../data/types";

function sec(symbol: string) {
  const s = demoSecurityBySymbol(symbol);
  if (s === undefined) throw new Error(`${symbol} missing`);
  return s;
}
const NVDA = sec("NVDA");
const SHEL = sec("SHEL");
const PETR4 = sec("PETR4");

function fixture(ds: CoreDatasetId, key: string, params: Record<string, string> = {}): ArrayBuffer {
  const buf = demoDataset(ds, key, params, DEMO_INSTANT_ISO);
  if (buf === null) throw new Error(`no fixture for ${ds}`);
  return buf;
}

const iso = (s: number): string => new Date(s * 1000).toISOString().slice(0, 10);

describe("rng", () => {
  it("FNV-1a and mulberry32 vectors", () => {
    expect(fnv1a32("")).toBe(0x811c9dc5);
    expect(fnv1a32("a")).toBe(0xe40c292c);
    expect(fnv1a32("foobar")).toBe(0xbf9cf968);
    expect(seedFor("ref.profile", "X")).toBe(fnv1a32("ref.profile|X"));
    const a = mulberry32(42);
    const b = mulberry32(42);
    const xs = Array.from({ length: 5 }, () => a());
    expect(Array.from({ length: 5 }, () => b())).toEqual(xs);
    expect(xs.every((x) => x >= 0 && x < 1)).toBe(true);
    expect(mulberry32(1)()).toBeCloseTo(0.6270739405881613, 15);
  });
});

describe("demo directory", () => {
  it("has syntactically canonical, unique, deterministic FIGIs and the required symbols", () => {
    expect(DEMO_QM_LIST.length).toBeGreaterThanOrEqual(16);
    const figis = new Set(DEMO_QM_LIST.map((x) => x.figi));
    expect(figis.size).toBe(DEMO_QM_LIST.length);
    for (const { figi } of DEMO_QM_LIST) expect(figi).toMatch(FIGI_RE);
    for (const s of ["NVDA", "AVGO", "AAPL", "MSFT", "AMD", "TSM", "MU", "QCOM", "PETR4", "VALE3", "ITUB4", "SHEL"]) expect(demoSecurityBySymbol(s)).toBeDefined();
    expect(NVDA).toMatchObject({ name: "NVIDIA Corp.", exchangeMic: "XNAS", currency: "USD", basePrice: 208 });
    expect(sec("AVGO")).toMatchObject({ name: "Broadcom Inc.", exchangeMic: "XNAS", basePrice: 364 });
    expect(PETR4).toMatchObject({ exchangeMic: "BVMF", currency: "BRL" });
    expect(SHEL).toMatchObject({ exchangeMic: "XLON", currency: "GBp" });
  });
});

describe("dataset fixtures decode with the SPEC-0011 §4.8.4 columns and types", () => {
  for (const ds of Object.keys(DATASET_SCHEMAS) as CoreDatasetId[]) {
    it(`${ds}: exact schema`, () => {
      const key = ds === "mkt.session_ref" ? figiListKey(DEMO_QM_LIST.map((x) => x.figi)) : NVDA.figi;
      expect(readSchema(fixture(ds, key))).toEqual(DATASET_SCHEMAS[ds].map((c) => ({ name: c.name, type: c.type, nullable: c.nullable })));
    });
  }

  it("mkt.session_ref column list is the SPEC-0021 list plus close_5d, close_1m", () => {
    expect(DATASET_SCHEMAS["mkt.session_ref"].map((c) => `${c.name} ${c.type}${c.nullable ? "?" : ""}`)).toEqual([
      "instrument utf8",
      "session_date utf8",
      "prev_close f64",
      "open f64?",
      "ytd_base f64",
      "hi_52w f64?",
      "lo_52w f64?",
      "avg_vol_10d f64?",
      "close_5d f64?",
      "close_1m f64?",
    ]);
  });

  it("ref.profile: one row, synthetic people, identifiers, nulls for a generic FIGI", () => {
    const p = decodeProfile(fixture("ref.profile", NVDA.figi));
    expect(p).toMatchObject({ figi: NVDA.figi, name: "NVIDIA Corp.", assetClass: "EQ", exchangeMic: "XNAS", currency: "USD", ceo: "CEO name withheld in demo", source: "demo" });
    expect(p?.website?.startsWith("https://")).toBe(true);
    expect(p?.isin).toMatch(/^US[0-9]{10}$/);
    expect(p?.lei).toMatch(/^[0-9A-Z]{18}[0-9]{2}$/);
    expect(typeof p?.leiParentReported).toBe("boolean");
    expect(p?.cik).toMatch(/^[0-9]{10}$/);
    expect(p?.cnpj).toBeNull();
    expect(p?.employees).toBe(NVDA.employees);
    expect(p?.fiscalYearEndMonth).toBe(1);
    expect(decodeRows(fixture("ref.profile", NVDA.figi))).toHaveLength(1);

    const br = decodeProfile(fixture("ref.profile", PETR4.figi));
    expect(br?.cnpj).toMatch(/^\d{2}\.\d{3}\.\d{3}\/0001-\d{2}$/);
    expect(br?.cik).toBeNull();

    const generic = decodeProfile(fixture("ref.profile", "DMGZZZZZZZZ1", { symbol: "ACME" }));
    expect(generic).toMatchObject({ figi: "DMGZZZZZZZZ1", name: "ACME demo company", website: null, ceo: null, employees: null, isin: null, lei: null, leiParentReported: null, cik: null });
  });

  it("ref.snapshot: every §4.8.4 field in order; BYOK fields null with provenance", () => {
    const rows = decodeSnapshot(fixture("ref.snapshot", NVDA.figi));
    expect(rows.map((r) => r.field)).toEqual([...SNAPSHOT_FIELDS]);
    const by = snapshotByField(rows);
    for (const f of ["float_shares", "insiders_pct", "institutions_pct", "eps_fwd", "short_pct_float", "short_ratio_days"]) {
      expect(by.get(f)).toMatchObject({ value: null, text: null, source: BYOK_FUNDAMENTALS_SOURCE, knownAtUtc: null });
    }
    expect(by.get("shares_out")?.value).toBe(NVDA.sharesOut);
    expect(by.get("revenue_ttm")).toMatchObject({ unit: "USD", source: "demo" });
    expect(by.get("ex_div_date")?.text).toMatch(/^\d{4}-\d{2}-\d{2}$/);
    expect(by.get("ex_div_date")?.value).toBeNull();
    expect(by.get("beta")?.formula).toContain("cov");
  });

  it("GBp fixture: amounts in GBP; 2,345 GBp x 1,000,000 shares = 23,450,000 GBP (§4.3 vector)", () => {
    const by = snapshotByField(decodeSnapshot(fixture("ref.snapshot", SHEL.figi)));
    expect(by.get("shares_out")?.value).toBe(1_000_000);
    expect(by.get("revenue_ttm")?.unit).toBe("GBP");
    const last = demoQuote(SHEL.figi, DEMO_INSTANT_MS).last;
    expect(last).toBe(2345);
    expect(last * 0.01 * (by.get("shares_out")?.value ?? Number.NaN)).toBeCloseTo(23_450_000, 6);
  });

  it("est.eps: next quarter + next two fiscal years, null report date preserved", () => {
    const rows = decodeEps(fixture("est.eps", NVDA.figi));
    expect(rows.map((r) => r.period)).toEqual(["2027Q4", "FY2027", "FY2028"]); // FY ends January
    expect(rows[0]?.periodEnd).toBe("2027-01-31");
    expect(rows[2]?.reportDate).toBeNull();
    expect(rows.every((r) => r.currency === "USD" && r.epsMean !== null && r.analysts !== null)).toBe(true);
    const dec = decodeEps(fixture("est.eps", sec("AMD").figi));
    expect(dec.map((r) => r.period)).toEqual(["2026Q4", "FY2026", "FY2027"]);
  });

  it("est.ratings: >= 8 rows, synthetic firms and analysts, nulls preserved, newest first", () => {
    const rows = decodeRatings(fixture("est.ratings", NVDA.figi));
    expect(rows.length).toBeGreaterThanOrEqual(8);
    for (const r of rows) {
      expect(r.firm).toMatch(/^Firm [A-F]$/);
      if (r.analyst !== null) expect(r.analyst).toMatch(/^Analyst \d+$/);
      expect(Date.parse(r.actionTsUtc)).toBeLessThanOrEqual(DEMO_INSTANT_MS);
    }
    expect(rows.some((r) => r.analyst === null)).toBe(true);
    expect(rows.some((r) => r.targetPrev === null)).toBe(true);
    const ts = rows.map((r) => Date.parse(r.actionTsUtc));
    expect([...ts].sort((a, b) => b - a)).toEqual(ts);
    expect(decodeRatings(demoDataset("est.ratings", NVDA.figi, {}, "2000-01-01T00:00:00Z") ?? new ArrayBuffer(0))).toEqual([]);
  });

  it("mkt.session_ref: one row per FIGI, consistent with demoDaily", () => {
    const figis = DEMO_QM_LIST.map((x) => x.figi);
    const rows = decodeSessionRef(fixture("mkt.session_ref", figiListKey(figis)));
    expect(rows.map((r) => r.instrument)).toEqual([...figis].sort());
    const r = rows.find((x) => x.instrument === NVDA.figi);
    const d = demoDaily(NVDA.figi);
    const L = d.length - 1;
    expect(r?.sessionDate).toBe("2026-12-07");
    expect(r?.prevClose).toBe(d.close[L - 1]);
    expect(r?.open).toBe(d.open[L]);
    expect(r?.close5d).toBe(d.close[L - 5]);
    expect(r?.close1m).toBe(d.close[L - 21]);
    let y = L;
    while (iso(d.time[y] ?? 0) >= "2026-01-01") y--;
    expect(iso(d.time[y] ?? 0)).toBe("2025-12-31");
    expect(r?.ytdBase).toBe(d.close[y]);
    expect(r?.hi52w).toBeGreaterThanOrEqual(Math.max(r?.prevClose ?? 0, d.high[L] ?? 0));
    expect(r?.lo52w).toBeLessThanOrEqual(d.low[L] ?? 0);
    expect(r?.avgVol10d).toBeGreaterThan(0);
    // A universe id yields no rows (no fixture rows, still the exact schema).
    expect(decodeSessionRef(fixture("mkt.session_ref", "WEI.CASH"))).toEqual([]);
  });

  it("unknown dataset ids have no fixture", () => {
    expect(demoDataset("universe.members", "x")).toBeNull();
  });

  it("figiListKey sorts, dedupes and caps at 500", () => {
    expect(figiListKey(["B", "A", "B"])).toBe("A,B");
    expect(() => figiListKey(Array.from({ length: 501 }, (_, i) => `F${i}`))).toThrow(RangeError);
  });
});

describe("arrow helpers: nulls stay null / NaN, never 0", () => {
  it("encodeRows / decodeRows round-trip nulls for every column type", () => {
    const defs = [
      { name: "s", type: "utf8", nullable: true },
      { name: "f", type: "f64", nullable: true },
      { name: "b", type: "bool", nullable: true },
      { name: "u8", type: "u8", nullable: true },
      { name: "u16", type: "u16", nullable: true },
      { name: "u32", type: "u32", nullable: true },
      { name: "i", type: "i64", nullable: true },
    ] as const;
    const buf = encodeRows(defs, [
      { s: "x", f: 1.5, b: true, u8: 7, u16: 300, u32: 70000, i: 5n },
      { s: null, f: null, b: null, u8: null, u16: null, u32: null, i: null },
      { s: "", f: Number.NaN, b: false, u8: 0, u16: 0, u32: 0, i: 0n },
    ]);
    expect(decodeRows(buf)).toEqual([
      { s: "x", f: 1.5, b: true, u8: 7, u16: 300, u32: 70000, i: 5 },
      { s: null, f: null, b: null, u8: null, u16: null, u32: null, i: null },
      { s: "", f: null, b: false, u8: 0, u16: 0, u32: 0, i: 0 },
    ]);
    expect(() => encodeRows([{ name: "x", type: "utf8", nullable: false }], [{ x: null }])).toThrow(RangeError);
  });

  it("OHLCV nulls at rows 3 and 41 (all columns) and a null volume at row 5 decode to NaN there only", () => {
    const n = 60;
    const b = allocBars(n);
    for (let i = 0; i < n; i++) {
      b.time[i] = 1_700_000_000 + i * 86_400;
      if (i === 3 || i === 41) continue;
      b.open[i] = 10 + i;
      b.high[i] = 11 + i;
      b.low[i] = 9 + i;
      b.close[i] = 10.5 + i;
      b.volume[i] = i === 5 ? Number.NaN : 1000 + i;
    }
    const d = decodeOhlcv(encodeOhlcv(b));
    expect(d.length).toBe(n);
    for (let i = 0; i < n; i++) {
      expect(d.time[i]).toBe(1_700_000_000 + i * 86_400);
      const missing = i === 3 || i === 41;
      for (const col of [d.open, d.high, d.low, d.close]) expect(Number.isNaN(col[i])).toBe(missing);
      expect(Number.isNaN(d.volume[i])).toBe(missing || i === 5);
      if (!missing) expect(d.close[i]).toBe(10.5 + i);
    }
    expect(decodeOhlcv(new ArrayBuffer(0)).length).toBe(0);
  });

  it("quotes round-trip with NaN for missing", () => {
    const rows = [
      { figi: NVDA.figi, tsNs: DEMO_INSTANT_MS * 1e6, bid: 1, ask: 2, last: 1.5, bidSize: 100, askSize: Number.NaN, volume: 10 },
    ];
    const back = decodeQuoteRows(encodeQuotes(rows));
    expect(back).toHaveLength(1);
    expect(back[0]).toMatchObject({ figi: NVDA.figi, tsNs: DEMO_INSTANT_MS * 1e6, bid: 1, ask: 2, last: 1.5, bidSize: 100, volume: 10 });
    expect(Number.isNaN(back[0]?.askSize)).toBe(true);
    expect(readSchema(encodeQuotes(rows)).map((c) => `${c.name}:${c.type}`)).toEqual([
      "figi:utf8",
      "timestamp_ns:i64",
      "bid:f64",
      "ask:f64",
      "last:f64",
      "bid_size:f64",
      "ask_size:f64",
      "volume:f64",
    ]);
  });

  it("decodeRows refuses more than 1,000 rows", () => {
    expect(() => decodeRows(encodeOhlcv(demoOhlcvBars(NVDA.figi, "1d")))).toThrow(RangeError);
  });
});

describe("OHLCV fixtures", () => {
  it("daily: weekdays 1990-01-02 .. 2026-12-07, ~9,600 bars, last close = base, complete", () => {
    const d = demoDaily(NVDA.figi, "NVDA");
    expect(d.length).toBeGreaterThan(9500);
    expect(d.length).toBeLessThan(9700);
    expect(iso(d.time[0] ?? 0)).toBe("1990-01-02");
    expect(iso(d.time[d.length - 1] ?? 0)).toBe("2026-12-07");
    expect(d.close[d.length - 1]).toBe(208);
    for (let i = 0; i < d.length; i++) {
      const wd = new Date((d.time[i] ?? 0) * 1000).getUTCDay();
      expect(wd !== 0 && wd !== 6).toBe(true);
      const [o, h, l, c, v] = [d.open[i] ?? NaN, d.high[i] ?? NaN, d.low[i] ?? NaN, d.close[i] ?? NaN, d.volume[i] ?? NaN];
      if (!(h >= Math.max(o, c) && l <= Math.min(o, c) && l > 0 && v > 0)) throw new Error(`bad bar ${i}`);
    }
    const tr = demoDaily(NVDA.figi, "NVDA", { mode: "TotalReturn" });
    expect(tr.close[tr.length - 1]).toBe(208);
    expect(tr.close[0]).toBeLessThan(d.close[0] ?? 0);
  });

  it("'1m': demo session NY 09:30..10:45 plus the previous 4 sessions; demo daily bar = its aggregate", () => {
    const m = demoOhlcvBars(NVDA.figi, "1m");
    expect(m.length).toBe(4 * 390 + 76);
    expect(new Date((m.time[m.length - 1] ?? 0) * 1000).toISOString()).toBe("2026-12-07T15:45:00.000Z");
    expect(new Date((m.time[m.length - 76] ?? 0) * 1000).toISOString()).toBe("2026-12-07T14:30:00.000Z");
    expect(new Date((m.time[0] ?? 0) * 1000).toISOString()).toBe("2026-12-01T14:30:00.000Z");
    const d = demoDaily(NVDA.figi);
    const L = d.length - 1;
    const from = m.length - 76;
    let hi = -Infinity;
    let lo = Infinity;
    let vol = 0;
    for (let i = from; i < m.length; i++) {
      hi = Math.max(hi, m.high[i] ?? NaN);
      lo = Math.min(lo, m.low[i] ?? NaN);
      vol += m.volume[i] ?? NaN;
    }
    expect(m.open[from]).toBe(d.open[L]);
    expect(m.close[m.length - 1]).toBe(d.close[L]);
    expect(hi).toBe(d.high[L]);
    expect(lo).toBe(d.low[L]);
    expect(vol).toBe(d.volume[L]);
    // London and Sao Paulo sessions end at the demo instant too.
    const ln = demoOhlcvBars(SHEL.figi, "1m");
    expect(new Date((ln.time[ln.length - 1] ?? 0) * 1000).toISOString()).toBe("2026-12-07T15:45:00.000Z");
    expect(ln.close[ln.length - 1]).toBe(2345);
    const br = demoOhlcvBars(PETR4.figi, "1m");
    expect(new Date((br.time[br.length - 166] ?? 0) * 1000).toISOString()).toBe("2026-12-07T13:00:00.000Z");
  });

  it("'5m'..'4h' aggregate the minute generator on the session open; '1w'/'1mo' resample daily", () => {
    const m1 = demoOhlcvBars(NVDA.figi, "1m");
    const m5 = demoOhlcvBars(NVDA.figi, "5m");
    expect(m5.close[m5.length - 1]).toBe(m1.close[m1.length - 1]);
    expect(new Date((m5.time[m5.length - 1] ?? 0) * 1000).toISOString()).toBe("2026-12-07T15:45:00.000Z");
    expect(demoOhlcvBars(NVDA.figi, "1h").length).toBe(59 * 7 + 2);
    const h4 = demoOhlcvBars(NVDA.figi, "4h");
    expect(new Date((h4.time[h4.length - 1] ?? 0) * 1000).toISOString()).toBe("2026-12-07T14:30:00.000Z");
    const w = demoOhlcvBars(NVDA.figi, "1w");
    expect(iso(w.time[w.length - 1] ?? 0)).toBe("2026-12-07");
    expect(new Date((w.time[0] ?? 0) * 1000).getUTCDay()).toBe(1);
    const mo = demoOhlcvBars(NVDA.figi, "1mo");
    expect(iso(mo.time[mo.length - 1] ?? 0)).toBe("2026-12-01");
    expect(mo.close[mo.length - 1]).toBe(208);
    const d = demoDaily(NVDA.figi);
    let v = 0;
    for (let i = 0; i < d.length; i++) v += d.volume[i] ?? 0;
    let vw = 0;
    for (let i = 0; i < w.length; i++) vw += w.volume[i] ?? 0;
    expect(vw).toBe(v);
  });

  it("startNs / endNs bound the bar open time (inclusive)", () => {
    const s = BigInt(Date.UTC(2026, 10, 2) / 1000) * 1_000_000_000n;
    const e = BigInt(Date.UTC(2026, 10, 6) / 1000) * 1_000_000_000n;
    const b = demoOhlcvBars(NVDA.figi, "1d", { startNs: s, endNs: e });
    expect(Array.from(b.time, iso)).toEqual(["2026-11-02", "2026-11-03", "2026-11-04", "2026-11-05", "2026-11-06"]);
  });

  it("every security's fixtures are finite and positive", () => {
    for (const s of DEMO_SECURITIES) {
      const d = demoDaily(s.figi);
      expect(d.close[d.length - 1]).toBe(s.basePrice);
      expect(d.low.every((x) => x > 0)).toBe(true);
    }
  });
});

describe("perf (§5: 100,000-bar Arrow decode < 8.33 ms)", () => {
  it("decodeOhlcv of a 100,000-bar buffer", () => {
    const n = 100_000;
    const b = allocBars(n);
    for (let i = 0; i < n; i++) {
      b.time[i] = 631_238_400 + i * 86_400;
      b.open[i] = 100 + (i % 50);
      b.high[i] = 101 + (i % 50);
      b.low[i] = 99 + (i % 50);
      b.close[i] = i % 997 === 0 ? Number.NaN : 100.5 + (i % 50);
      b.volume[i] = 1000 + i;
    }
    const buf = encodeOhlcv(b);
    for (let i = 0; i < 10; i++) decodeOhlcv(buf);
    const times: number[] = [];
    for (let r = 0; r < 21; r++) {
      const t0 = performance.now();
      const d = decodeOhlcv(buf);
      times.push(performance.now() - t0);
      expect(d.length).toBe(n);
    }
    times.sort((x, y) => x - y);
    const median = times[Math.floor(times.length / 2)] ?? Infinity;
    process.stdout.write(`arrow_ohlcv_decode_100k_median_ms=${median.toFixed(3)}\n`);
    expect(median).toBeLessThan(8.33);
  });
});

describe("mkt.session_ref on the shell's mock path", () => {
  it("returns a row for a placeholder FIGI, priced from params.symbol, and none for a universe id", () => {
    const placeholder = "BBGPLACEHOLD";
    const buf = demoDataset("mkt.session_ref", placeholder, { symbol: "NVDA" });
    const rows = decodeRows(buf ?? new ArrayBuffer(0));
    expect(rows).toHaveLength(1);
    const nvda = demoDaily(placeholder, "NVDA");
    expect(rows[0]?.["prev_close"]).toBe(nvda.close[nvda.length - 2]);
    expect(decodeRows(demoDataset("mkt.session_ref", "US.LARGE_CAP", {}) ?? new ArrayBuffer(0))).toHaveLength(0);
  });
});

describe("quote rows with no top of book (SPEC-0006 A4.5)", () => {
  it("reads a zero price with a zero size as a missing side, keeps a real side", () => {
    const back = decodeQuoteRows(
      encodeQuotes([
        { figi: "BBG000B9XRY4", tsNs: 1_000, bid: 0, ask: 0, last: 38.25, bidSize: 0, askSize: 0, volume: 1_234_500 },
        { figi: "BBG000B9XRY4", tsNs: 2_000, bid: 38.2, ask: 0, last: 38.25, bidSize: 100, askSize: 5, volume: 1_234_600 },
      ]),
    );
    expect(back[0]?.bid).toBeNaN();
    expect(back[0]?.ask).toBeNaN();
    expect(back[0]?.bidSize).toBeNaN();
    expect(back[0]?.last).toBe(38.25);
    expect(back[0]?.volume).toBe(1_234_500);
    expect(back[1]?.bid).toBe(38.2);
    expect(back[1]?.ask).toBe(0);
    expect(back[1]?.askSize).toBe(5);
  });
});
