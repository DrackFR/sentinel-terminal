// Derivatives / FX pack models (SPEC-0021 A5): decoders of the host batches, chain shaping, FX cross matrix,
// OVME prefill and valuation, book ladder, ALLQ parity, symbol mapping. Synthetic buffers only.
import { describe, expect, it } from "vitest";
import { guessClass, allqRows } from "../allq";
import { crossMatrix, decodeAllQuotes, decodeBook, decodeChain, decodeFunding, decodeFx, decodeOverview, decodeTrades, mid, parityUsd, putCall, strikeRows } from "../data/datasets";
import { fxChangePct, fxDigits, fxSourceLabel } from "../fx";
import { smilePaths } from "../ovd";
import { prefillFromChain, valueOption } from "../ovme";
import { keyedTrades, ladder, pxDigits } from "../perp";
import { coinOf, hostSymbol, ovmeModifier, parseOvmeModifier, reasonStatement, unsettled } from "../shared";
import { allqBuffer, bookBuffer, chainBuffer, EXPIRY2_S, EXPIRY_S, fundingBuffer, fxBuffer, NOW_MS, overviewBuffer, tradesBuffer } from "./fixtures";

describe("symbols", () => {
  it("maps listings to host symbols", () => {
    expect(hostSymbol("AAPL US")).toBe("AAPL");
    expect(hostSymbol("PETR4 B3")).toBe("PETR4.SA");
    expect(hostSymbol("vale3")).toBe("VALE3.SA");
    expect(hostSymbol("PETR4.SA")).toBe("PETR4.SA");
    expect(hostSymbol("BRK-B")).toBe("BRK-B");
    expect(hostSymbol("")).toBeNull();
    expect(hostSymbol("a/b")).toBeNull();
  });
  it("finds the coin of a crypto listing", () => {
    expect(coinOf("BTCUSDT")).toBe("BTC");
    expect(coinOf("eth-usd")).toBe("ETH");
    expect(coinOf("SOL PERP")).toBe("SOL");
    expect(coinOf(undefined)).toBe("BTC");
    expect(coinOf("$$$", "ETH")).toBe("ETH");
  });
  it("guesses the ALLQ class", () => {
    expect(guessClass("BTC")).toBe("crypto");
    expect(guessClass("ETHUSDT")).toBe("crypto");
    expect(guessClass("PETR4 B3")).toBe("equity");
    expect(guessClass("AAPL")).toBe("equity");
  });
  it("round-trips the OVME modifier", () => {
    const m = ovmeModifier("put", 182.5, EXPIRY_S);
    expect(m).toBe(`P182.5@${EXPIRY_S}`);
    expect(parseOvmeModifier(m)).toEqual({ side: "put", strike: 182.5, expiry: EXPIRY_S });
    expect(parseOvmeModifier("nonsense")).toBeNull();
    expect(parseOvmeModifier(undefined)).toBeNull();
  });
  it("words host reasons honestly", () => {
    expect(reasonStatement(null, "option chains")).toBeNull();
    expect(reasonStatement("NOT_COVERED", "option chains")?.lead).toBe("Option chains are not covered for this market.");
    expect(reasonStatement("NO_SOURCE", "option chains")?.rest).toContain("personal use");
    expect(reasonStatement("NOT_KNOWN_AS_OF", "x")?.lead).toBe("Loading x…");
    expect(unsettled("live", "NOT_KNOWN_AS_OF", false)).toBe(true);
    expect(unsettled("pending", null, false)).toBe(true);
    expect(unsettled("live", null, false)).toBe(false);
  });
});

describe("options", () => {
  it("decodes a chain with status and pairs calls with puts by strike", () => {
    const c = decodeChain(chainBuffer());
    expect(c.symbol).toBe("XYZ");
    expect(c.personalUse).toBe(true);
    expect(c.state).toBe("live");
    expect(c.underlying).toEqual({ price: 101, prevClose: 100, currency: "USD", name: "Xyz Corp" });
    expect(c.expiries).toEqual([EXPIRY_S, EXPIRY2_S]);
    expect(c.expiry).toBe(EXPIRY_S);
    expect(c.contracts).toHaveLength(6);
    const rows = strikeRows(c.contracts);
    expect(rows.map((r) => r.strike)).toEqual([90, 100, 110]);
    expect(rows[1]?.call?.bid).toBe(3.9);
    expect(rows[1]?.put?.ask).toBe(3.6);
    expect(rows[2]?.call?.last).toBeNull();
    expect(rows[2]?.put?.iv).toBeNull();
    expect(mid(rows[1]?.call ?? null)).toBeCloseTo(4.0, 10);
    expect(mid(null)).toBeNull();
  });
  it("keeps the NOT_COVERED reason of a B3 chain", () => {
    const c = decodeChain(chainBuffer({ empty: true, reason: "NOT_COVERED", symbol: "PETR4.SA" }));
    expect(c.contracts).toEqual([]);
    expect(c.reason).toBe("NOT_COVERED");
    expect(c.personalUse).toBe(false);
  });
  it("decodes the overview with smiles grouped per expiry", () => {
    const o = decodeOverview(overviewBuffer());
    expect(o.summaries).toHaveLength(2);
    const s = o.summaries[0];
    expect(s?.smile.map((p) => p.strike)).toEqual([90, 100, 110]);
    expect(s?.atmIv).toBe(0.255);
    expect(putCall(s?.putVolume ?? 0, s?.callVolume ?? 0)).toBeCloseTo(1110 / 1070, 10);
    expect(putCall(100, 0)).toBeNull();
    expect(o.summaries[1]?.smile).toHaveLength(2);
  });
  it("draws smile paths only with two strikes and an IV", () => {
    const o = decodeOverview(overviewBuffer());
    const p = smilePaths(o.summaries[0]?.smile ?? [], 300, 100);
    expect(p?.call.split(" ")).toHaveLength(3);
    expect(p?.put.split(" ")).toHaveLength(2);
    expect(p?.minIv).toBe(0.22);
    expect(p?.maxIv).toBe(0.34);
    expect(smilePaths([{ strike: 1, callIv: 0.2, putIv: null }], 10, 10)).toBeNull();
  });
});

describe("OVME", () => {
  it("prefills the ATM call from the chain", () => {
    const f = prefillFromChain(decodeChain(chainBuffer()), NOW_MS, null);
    expect(f.kind).toBe("call");
    expect(f.spot).toBe(101);
    expect(f.strike).toBe(100);
    expect(f.volPct).toBe(25);
    expect(f.marketPrice).toBeCloseTo(4.0, 10);
    // To the 16:00 New York close (21:00 UTC) of the expiry date, not Yahoo's 00:00 UTC stamp.
    expect(f.days).toBeCloseTo((Date.UTC(2027, 0, 15, 21) - NOW_MS) / 86_400_000, 1);
  });
  it("prefills the contract named by the modifier", () => {
    const f = prefillFromChain(decodeChain(chainBuffer()), NOW_MS, { side: "put", strike: 90 });
    expect(f.kind).toBe("put");
    expect(f.strike).toBe(90);
    expect(f.volPct).toBe(34);
    expect(f.marketPrice).toBeCloseTo(0.45, 10);
  });
  it("values the form and recovers the vol from the model price", () => {
    const base = { kind: "call" as const, spot: 42, strike: 40, days: 182.5, ratePct: 10, divPct: 0, volPct: 20, marketPrice: null };
    const out = valueOption(base);
    expect(out.model?.price).toBeCloseTo(4.76, 2); // Hull, Options, Futures and Other Derivatives, ex. 15.6
    expect(out.iv).toBeNull();
    const back = valueOption({ ...base, marketPrice: out.model?.price ?? 0 });
    expect(back.iv).toBeCloseTo(0.2, 6);
    expect(valueOption({ ...base, spot: null }).model).toBeNull();
    expect(valueOption({ ...base, volPct: null }).model).toBeNull();
  });
});

describe("FX", () => {
  it("decodes rows and labels the source", () => {
    const s = decodeFx(fxBuffer());
    expect(s.rows.map((r) => r.pair)).toEqual(["EURUSD", "USDJPY", "USDBRL", "GBPBRL"]);
    expect(fxSourceLabel(s.rows[0]!)).toBe("Personal use, delayed");
    expect(fxSourceLabel(s.rows[3]!)).toBe("Rates are unavailable.");
    expect(fxChangePct(s.rows[0]!)).toBeCloseTo((1 / 0.99 - 1) * 100, 8);
    const ptax = decodeFx(fxBuffer(false));
    expect(fxSourceLabel(ptax.rows[0]!)).toBe("PTAX 2026-12-08");
    expect(ptax.rows[0]!.state).toBe("eod");
    expect(fxSourceLabel(ptax.rows[1]!)).toBe("No source for rates.");
  });
  it("crosses every rate through USD", () => {
    const m = crossMatrix(decodeFx(fxBuffer()).rows, ["USD", "EUR", "JPY", "BRL", "GBP"]);
    expect(m[0]?.[0]).toBe(1);
    expect(m[1]?.[0]).toBeCloseTo(1.1, 10); // EUR → USD
    expect(m[0]?.[2]).toBeCloseTo(150, 8); // USD → JPY
    expect(m[1]?.[3]).toBeCloseTo(5.5, 8); // EUR → BRL = 1.1 × 5
    expect(m[3]?.[2]).toBeCloseTo(30, 8); // BRL → JPY = 150 / 5
    expect(m[4]?.[0]).toBeNull(); // GBP has no USD leg here
    expect(m[0]?.[4]).toBeNull();
  });
  it("picks digits by magnitude", () => {
    expect(fxDigits(150)).toBe(2);
    expect(fxDigits(1.1)).toBe(4);
    expect(fxDigits(0.005)).toBe(6);
    expect(fxDigits(null)).toBe(4);
  });
});

describe("perps", () => {
  it("decodes the book best first with the context", () => {
    const b = decodeBook(bookBuffer());
    expect(b.bids.map((l) => l.px)).toEqual([90_000, 89_999]);
    expect(b.asks.map((l) => l.px)).toEqual([90_002, 90_003, 90_005]);
    expect(b.context.coin).toBe("BTC");
    expect(b.context.funding8h).toBe(0.0001);
    expect(b.context.openInterestUsd).toBe(2.7e9);
    const rows = ladder(b.bids, b.asks, 10);
    expect(rows).toHaveLength(3);
    expect(rows[1]?.bidCum).toBe(3.5);
    expect(rows[2]?.bid).toBeNull();
    expect(rows[2]?.askCum).toBe(4.5);
    expect(ladder(b.bids, b.asks, 2)).toHaveLength(2);
  });
  it("decodes trades newest first and keys repeated prints apart", () => {
    const t = decodeTrades(tradesBuffer()).trades;
    expect(t[0]?.atMs).toBe(NOW_MS - 1000);
    expect(t[2]?.buy).toBe(false);
    const keys = keyedTrades(t).map((r) => r.key);
    expect(new Set(keys).size).toBe(3);
  });
  it("decodes funding oldest first", () => {
    const f = decodeFunding(fundingBuffer()).funding;
    expect(f.map((p) => p.rate)).toEqual([0.00001, 0.0000125]);
    expect(f[1]?.premium).toBeNull();
  });
  it("picks price digits from the level", () => {
    expect(pxDigits(90_000)).toBe(1);
    expect(pxDigits(150)).toBe(2);
    expect(pxDigits(0.5)).toBe(6);
  });
});

describe("ALLQ", () => {
  it("computes the USD parity per primary share of cross-listings", () => {
    const q = decodeAllQuotes(allqBuffer("equity"));
    expect(q.usdBrl).toBe(5);
    expect(parityUsd(q.rows[0]!, q.usdBrl)).toBeCloseTo(8, 10);
    expect(parityUsd(q.rows[1]!, q.usdBrl)).toBeCloseTo(8.2, 10);
    expect(parityUsd(q.rows[0]!, null)).toBeNull();
    const rows = allqRows(q);
    expect(rows[0]?.premiumPct).toBeCloseTo(0, 10);
    expect(rows[1]?.premiumPct).toBeCloseTo(2.5, 8);
  });
  it("compares crypto venues against the first priced line", () => {
    const rows = allqRows(decodeAllQuotes(allqBuffer("crypto")));
    expect(rows).toHaveLength(3);
    expect(rows[1]?.premiumPct).toBeCloseTo((90_050 / 90_000 - 1) * 100, 8);
    expect(rows[2]?.funding8h).toBe(0.0001);
  });
});
