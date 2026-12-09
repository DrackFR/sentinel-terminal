// Equities pack decoders and pure helpers (batch C): `eq.*` rows by kind, status metadata, nulls kept as
// null, listing parsing, screen params and statements. Synthetic buffers only.
import { describe, expect, it } from "vitest";
import { encodeTable } from "../../monitors/data/arrow";
import {
  annualDividends,
  decodeAnalyst,
  decodeDividends,
  decodeEarnings,
  decodeEstimates,
  decodeHolders,
  decodeScreen,
  decodeShort,
  decodeStatus,
  isB3,
  listingOf,
  screenParams,
  STATUS_KEY,
} from "../data";
import { DEFAULT_FILTERS as DEFAULT_SCREEN_FILTERS_FOR_TEST } from "../eqs";
import { statementOf } from "../shared";
import { periodLabel, revision30d, trendLabel } from "../views";

const status = (o: Record<string, unknown>): Record<string, string> => ({ [STATUS_KEY]: JSON.stringify({ state: "live", reason: null, source: "yahoo", personal_use: true, known_at: "2026-12-09T12:00:00Z", refreshing: false, ...o }) });

describe("listing", () => {
  it("reads the panel's symbol display", () => {
    expect(listingOf("PETR4 B3")).toEqual({ ticker: "PETR4", exchange: "B3" });
    expect(listingOf("aapl us")).toEqual({ ticker: "AAPL", exchange: "US" });
    expect(listingOf("BRK.B US")).toEqual({ ticker: "BRK-B", exchange: "US" });
    expect(listingOf("VALE3")).toEqual({ ticker: "VALE3", exchange: "B3" });
    expect(listingOf("MSFT")).toEqual({ ticker: "MSFT", exchange: "US" });
    expect(listingOf(undefined)).toBeNull();
    expect(listingOf("  ")).toBeNull();
    expect(isB3({ ticker: "PETR4", exchange: "B3" })).toBe(true);
    expect(isB3({ ticker: "AAPL", exchange: "US" })).toBe(false);
  });
});

describe("status", () => {
  it("decodes the metadata and defaults to unavailable", () => {
    const s = decodeStatus(new Map(Object.entries(status({ name: "Synth Inc", currency: "USD", sectors: ["Finance", 3] }))));
    expect(s.state).toBe("live");
    expect(s.personalUse).toBe(true);
    expect(s.knownAtMs).toBe(Date.parse("2026-12-09T12:00:00Z"));
    expect(s.name).toBe("Synth Inc");
    expect(s.sectors).toEqual(["Finance"]);
    const none = decodeStatus(new Map([[STATUS_KEY, "not json"]]));
    expect(none.state).toBe("unavailable");
    expect(none.knownAtMs).toBeNull();
  });
});

describe("decoders", () => {
  it("ANR splits target, trend and action rows", () => {
    const buf = encodeTable(
      [
        { name: "kind", type: "utf8", values: ["target", "trend", "action"] },
        { name: "period", type: "utf8", values: [null, "0m", null] },
        { name: "date", type: "utf8", values: [null, null, "2026-11-30"] },
        { name: "firm", type: "utf8", values: [null, null, "Synth Securities"] },
        { name: "to_grade", type: "utf8", values: [null, null, "Buy"] },
        { name: "price_target", type: "f64", values: [null, null, 12] },
        { name: "strong_buy", type: "u32", values: [null, 3, null] },
        { name: "buy", type: "u32", values: [null, 4, null] },
        { name: "hold", type: "u32", values: [null, null, null] },
        { name: "price", type: "f64", values: [10, null, null] },
        { name: "target_mean", type: "f64", values: [11.5, null, null] },
        { name: "target_high", type: "f64", values: [null, null, null] },
        { name: "analysts", type: "u32", values: [7, null, null] },
        { name: "rec_key", type: "utf8", values: ["buy", null, null] },
      ],
      status({}),
    );
    const { analyst } = decodeAnalyst(buf);
    expect(analyst?.targetMean).toBe(11.5);
    expect(analyst?.targetHigh).toBeNull();
    expect(analyst?.trend).toEqual([{ period: "0m", strongBuy: 3, buy: 4, hold: 0, sell: 0, strongSell: 0 }]);
    expect(analyst?.actions[0]).toMatchObject({ firm: "Synth Securities", toGrade: "Buy", fromGrade: null, priceTarget: 12 });
    expect(decodeAnalyst(encodeTable([{ name: "kind", type: "utf8", values: [] }], status({ reason: "NO_DATA" }))).analyst).toBeNull();
  });

  it("EE keeps the trend oldest first and nulls as null", () => {
    const buf = encodeTable(
      [
        { name: "period", type: "utf8", values: ["0q"] },
        { name: "eps_avg", type: "f64", values: [1.1] },
        { name: "eps_trend_current", type: "f64", values: [1.1] },
        { name: "eps_trend_30d", type: "f64", values: [1.0] },
        { name: "eps_trend_90d", type: "f64", values: [null] },
        { name: "up_30d", type: "u32", values: [2] },
      ],
      status({}),
    );
    const [e] = decodeEstimates(buf).estimates;
    expect(e?.epsTrend).toEqual([null, null, 1.0, null, 1.1]);
    expect(e?.revAvg).toBeNull();
    expect(e === undefined ? null : revision30d(e)).toBeCloseTo(0.1);
    expect(periodLabel("+1y")).toBe("Next year");
    expect(trendLabel("-2m")).toBe("2 months ago");
    expect(trendLabel("0m")).toBe("Now");
  });

  it("ERN reads next, reports and periods", () => {
    const buf = encodeTable(
      [
        { name: "kind", type: "utf8", values: ["next", "report", "period"] },
        { name: "date", type: "utf8", values: ["2027-01-28", null, null] },
        { name: "estimated", type: "bool", values: [true, null, null] },
        { name: "quarter_end", type: "utf8", values: [null, "2026-09-30", null] },
        { name: "eps_actual", type: "f64", values: [null, 1.2, null] },
        { name: "eps_estimate", type: "f64", values: [null, 1.0, null] },
        { name: "surprise_pct", type: "f64", values: [null, 0.2, null] },
        { name: "label", type: "utf8", values: [null, null, "3Q2026"] },
        { name: "freq", type: "utf8", values: [null, null, "quarterly"] },
        { name: "revenue", type: "f64", values: [null, null, 5e9] },
      ],
      status({}),
    );
    const { earnings } = decodeEarnings(buf);
    expect(earnings.next).toMatchObject({ date: "2027-01-28", estimated: true, epsAvg: null });
    expect(earnings.history).toEqual([{ quarterEnd: "2026-09-30", epsActual: 1.2, epsEstimate: 1.0, epsDifference: null, surprisePct: 0.2 }]);
    expect(earnings.periods).toEqual([{ label: "3Q2026", freq: "quarterly", revenue: 5e9, earnings: null }]);
  });

  it("DVD reads the summary and sums payments by year", () => {
    const buf = encodeTable(
      [
        { name: "kind", type: "utf8", values: ["summary", "dividend", "dividend", "dividend"] },
        { name: "ex_date", type: "utf8", values: [null, "2025-03-01", "2025-09-01", "2026-03-01"] },
        { name: "amount", type: "f64", values: [null, 0.5, 0.25, 1] },
        { name: "yield_ttm", type: "f64", values: [0.04, null, null, null] },
      ],
      status({}),
    );
    const { dividends } = decodeDividends(buf);
    expect(dividends?.yieldTtm).toBe(0.04);
    expect(dividends?.rateFwd).toBeNull();
    expect(dividends?.history).toHaveLength(3);
    expect(annualDividends(dividends?.history ?? [])).toEqual([
      { year: "2025", total: 0.75, count: 2 },
      { year: "2026", total: 1, count: 1 },
    ]);
  });

  it("HDS reads the breakdown and every holder kind", () => {
    const buf = encodeTable(
      [
        { name: "kind", type: "utf8", values: ["breakdown", "institution", "fund", "insider"] },
        { name: "name", type: "utf8", values: [null, "Synth Capital", "Synth Index Fund", "J. Doe"] },
        { name: "pct_held", type: "f64", values: [null, 0.07, 0.03, null] },
        { name: "relation", type: "utf8", values: [null, null, null, "Director"] },
        { name: "date", type: "utf8", values: [null, null, null, "2026-10-01"] },
        { name: "report_date", type: "utf8", values: [null, "2026-09-30", "2026-09-30", null] },
        { name: "institutions_pct", type: "f64", values: [0.6, null, null, null] },
        { name: "institutions_count", type: "u32", values: [1200, null, null, null] },
      ],
      status({}),
    );
    const { holders } = decodeHolders(buf);
    expect(holders?.institutionsPct).toBe(0.6);
    expect(holders?.institutionsCount).toBe(1200);
    expect(holders?.rows.map((r) => r.kind)).toEqual(["institution", "fund", "insider"]);
    expect(holders?.rows[2]).toMatchObject({ relation: "Director", reportDate: "2026-10-01" });
  });

  it("SI reads one row or none", () => {
    const buf = encodeTable([{ name: "shares_short", type: "f64", values: [1e6] }, { name: "short_pct_float", type: "f64", values: [null] }], status({}));
    expect(decodeShort(buf).short).toMatchObject({ sharesShort: 1e6, shortPctFloat: null });
    expect(decodeShort(encodeTable([{ name: "shares_short", type: "f64", values: [] }], status({ reason: "NOT_COVERED" }))).short).toBeNull();
  });

  it("EQS rows need a ticker and an exchange", () => {
    const buf = encodeTable(
      [
        { name: "ticker", type: "utf8", values: ["SYNA", null] },
        { name: "exchange", type: "utf8", values: ["US", "US"] },
        { name: "pe", type: "f64", values: [null, 3] },
        { name: "mcap_usd", type: "f64", values: [2e9, 1e9] },
      ],
      status({ total: 2, sectors: ["Finance"] }),
    );
    const { status: s, rows } = decodeScreen(buf);
    expect(rows).toHaveLength(1);
    expect(rows[0]).toMatchObject({ ticker: "SYNA", pe: null, mcapUsd: 2e9 });
    expect(s.total).toBe(2);
  });
});

describe("screen params", () => {
  it("omits empty bounds and scales the UI units", () => {
    expect(screenParams(DEFAULT_SCREEN_FILTERS_FOR_TEST)).toEqual({ sort: "mcap", desc: "1", limit: "300" });
    const p = screenParams({ ...DEFAULT_SCREEN_FILTERS_FOR_TEST, sector: "Finance", mcapMinBn: 2, volumeMinM: 1.5, peMax: 15, descending: false, sort: "pe" });
    expect(p).toEqual({ sort: "pe", desc: "0", limit: "300", sector: "Finance", mcap_min: "2000000000", volume_min: "1500000", pe_max: "15" });
  });
});

describe("statements", () => {
  const listing = { ticker: "PETR4", exchange: "B3" };
  const st = (o: Record<string, unknown>) => decodeStatus(new Map(Object.entries(status(o))));
  it("say why a panel is empty, or wait while the host fetches", () => {
    expect(statementOf({ noun: "Short interest" }, st({ reason: "NO_SOURCE", personal_use: false }), listing)?.lead).toBe("Short interest needs personal-use sources.");
    expect(statementOf({ noun: "Short interest", notCoveredRest: "US only." }, st({ reason: "NOT_COVERED" }), listing)).toEqual({ lead: "Short interest: not covered for PETR4 B3.", rest: "US only." });
    expect(statementOf({ noun: "Holders" }, st({ reason: "NO_DATA" }), listing)?.lead).toBe("Holders: nothing for PETR4 B3.");
    expect(statementOf({ noun: "Holders" }, st({ state: "pending", refreshing: true }), listing)).toBeNull();
    expect(statementOf({ noun: "Holders" }, st({ reason: "NOT_KNOWN_AS_OF" }), listing)).toBeNull();
    expect(statementOf({ noun: "Holders" }, st({ reason: "RATE_LIMITED", state: "unavailable" }), listing)?.rest).toContain("rate limited");
  });
});
