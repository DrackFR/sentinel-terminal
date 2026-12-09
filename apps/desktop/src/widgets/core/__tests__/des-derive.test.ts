// @vitest-environment jsdom
import { describe, expect, it, vi } from "vitest";

vi.mock("lightweight-charts", async () => (await import("./helpers/fake-lwc")).fakeLightweightCharts());
import type { SnapshotRow } from "../data/datasets";
import { snapshotByField } from "../data/datasets";
import {
  DERIVED_IDS,
  MISSING,
  QUOTE_CCY_UNKNOWN,
  SNAPSHOT_UNAVAILABLE,
  deriveRows,
  priceCell,
  priceConversionText,
  servedCell,
} from "../des/derive";
import type { PriceInput } from "../des/derive";
import { fiscalYearEnd, pickEpsColumns, reportMonth } from "../des/eps";
import { fmtActionDate, fmtTarget, recentRatings, targetChange } from "../des/ratings";
import { lastCloseOf, lastSession } from "../des/price-card";
import type { Bars } from "../chart/core/types";

const KNOWN = "2026-11-20T21:00:00Z";
const BYOK = "Requires EODHD Fundamentals (BYOK)";

function snap(field: string, value: number | null, unit: string | null, extra: Partial<SnapshotRow> = {}): SnapshotRow {
  return {
    figi: "FIGTEST00001",
    field,
    value,
    text: null,
    unit,
    source: value === null ? BYOK : "demo",
    knownAtUtc: value === null ? null : KNOWN,
    formula: null,
    ...extra,
  };
}

/** SHEL-like snapshot: amounts in GBP, 1,000,000 shares. */
function gbSnapshot(): ReadonlyMap<string, SnapshotRow> {
  return snapshotByField([
    snap("shares_out", 1_000_000, "shares"),
    snap("revenue_ttm", 4_690_000, "GBP"),
    snap("book_value", 11_725_000, "GBP"),
    snap("ebitda_ttm", 2_000_000, "GBP"),
    snap("net_debt", 1_000_000, "GBP"),
    snap("eps_ttm", 1.17, "GBP"),
    snap("eps_fwd", null, null),
    snap("dps_ttm", 0.469, "GBP"),
    snap("dps_fwd", 0.5, "GBP"),
  ]);
}

const QUOTE_AT = "2026-12-07T15:45:01Z";
const GBP_PRICE: PriceInput = { value: 2345, ccy: "GBp", source: "demo", label: "live quote", knownAtUtc: QUOTE_AT };

describe("DES derived rows (§4.3 minor units, SPEC-0011 §4.8.4)", () => {
  it("Market Cap is 23,450,000 GBP for 2,345 GBp x 1,000,000 shares (shown 23.45M GBP), with the exact value and the conversion in its tooltip", () => {
    const rows = deriveRows(GBP_PRICE, gbSnapshot());
    expect(rows.market_cap.text).toBe("23.45M GBP");
    expect(rows.market_cap.value).toBe(23_450_000);
    expect(rows.market_cap.tooltip).toContain("Market Cap 23,450,000 GBP");
    expect(rows.market_cap.tooltip).toContain("Price 2,345 GBp = 23.45 GBP");
    expect(rows.market_cap.tooltip).toContain("Market Cap = Price × Shares Out");
    expect(rows.market_cap.tooltip).toContain(`known at ${KNOWN}`);
    expect(rows.market_cap.tooltip).toContain("source demo");
  });

  it("applies k to every price-mixed row (EV = market cap + net_debt)", () => {
    const rows = deriveRows(GBP_PRICE, gbSnapshot());
    const mcap = 23.45 * 1_000_000;
    expect(rows.ev.value).toBeCloseTo(mcap + 1_000_000, 6);
    expect(rows.p_sales.value).toBeCloseTo(mcap / 4_690_000, 9);
    expect(rows.p_book.value).toBeCloseTo(mcap / 11_725_000, 9);
    expect(rows.ev_ebitda.value).toBeCloseTo((mcap + 1_000_000) / 2_000_000, 9);
    expect(rows.ev_r.value).toBeCloseTo((mcap + 1_000_000) / 4_690_000, 9);
    expect(rows.trl_pe.value).toBeCloseTo(23.45 / 1.17, 9);
    expect(rows.trl_yld.value).toBeCloseTo((0.469 / 23.45) * 100, 9);
    expect(rows.fwd_yld.value).toBeCloseTo((0.5 / 23.45) * 100, 9);
    for (const id of DERIVED_IDS) {
      if (id === "fwd_pe") continue;
      expect(rows[id].tooltip, id).toContain("Price 2,345 GBp = 23.45 GBP");
    }
    expect(rows.trl_pe.text).toBe("20.04x");
    expect(rows.trl_yld.text).toBe("2.00%");
  });

  it("a missing BYOK input renders — with the input's provenance", () => {
    const rows = deriveRows(GBP_PRICE, gbSnapshot());
    expect(rows.fwd_pe.text).toBe(MISSING);
    expect(rows.fwd_pe.value).toBeNull();
    expect(rows.fwd_pe.missing).toBe(true);
    expect(rows.fwd_pe.tooltip).toContain(BYOK);
  });

  it("an unknown quote currency renders every price-mixed row as — with 'Quote currency unknown'", () => {
    for (const ccy of [null, ""]) {
      const rows = deriveRows({ ...GBP_PRICE, ccy }, gbSnapshot());
      for (const id of DERIVED_IDS) {
        expect(rows[id].text).toBe(MISSING);
        expect(rows[id].tooltip).toBe(QUOTE_CCY_UNKNOWN);
      }
    }
  });

  it("a major-unit quote needs no conversion (k = 1)", () => {
    const rows = deriveRows({ value: 208, ccy: "USD", source: "demo", label: "live quote", knownAtUtc: QUOTE_AT }, snapshotByField([snap("shares_out", 24_400_000_000, "shares")]));
    expect(rows.market_cap.text).toBe("5.08T USD");
    expect(rows.market_cap.tooltip).toContain("Market Cap 5,075,200,000,000 USD");
    expect(rows.market_cap.tooltip).toContain("Price 208 USD");
    expect(rows.market_cap.tooltip).not.toMatch(/Price 208 USD = /);
  });

  it("missing price, unit clash and non-positive denominators stay missing, never 0", () => {
    const noPrice = deriveRows({ value: null, ccy: "GBp", source: "quote", label: "no price yet", knownAtUtc: null }, gbSnapshot());
    for (const id of DERIVED_IDS) expect(noPrice[id].text).toBe(MISSING);
    const clash = deriveRows(GBP_PRICE, snapshotByField([snap("shares_out", 1_000_000, "shares"), snap("revenue_ttm", 1_000, "USD")]));
    expect(clash.p_sales.text).toBe(MISSING);
    expect(clash.p_sales.tooltip).toContain("Revenue TTM is in USD, the price in GBP");
    const neg = deriveRows(GBP_PRICE, snapshotByField([snap("eps_ttm", -1, "GBP")]));
    expect(neg.trl_pe.text).toBe(MISSING);
    expect(neg.trl_pe.tooltip).toContain("Not meaningful");
  });

  it("the price input line and the Stats price cell carry the price's known_at (D5)", () => {
    const rows = deriveRows(GBP_PRICE, gbSnapshot());
    for (const id of DERIVED_IDS) {
      expect(rows[id].tooltip, id).toContain(`Price 2,345 GBp = 23.45 GBP (live quote, source demo, known at ${QUOTE_AT})`);
    }
    expect(priceCell(GBP_PRICE, 2).tooltip).toContain(`Price (live quote, source demo, known at ${QUOTE_AT})`);
    const close: PriceInput = { value: 2300, ccy: "GBp", source: "OHLCV history", label: "last close, Raw", knownAtUtc: "2026-12-04T00:00:00.000Z" };
    expect(deriveRows(close, gbSnapshot()).market_cap.tooltip).toContain("(last close, Raw, source OHLCV history, known at 2026-12-04T00:00:00.000Z)");
    expect(priceCell(close, 2).tooltip).toContain("known at 2026-12-04T00:00:00.000Z");
    // Unknown known_at: no empty "known at".
    expect(priceCell({ ...GBP_PRICE, knownAtUtc: null }, 2).tooltip).not.toContain("known at");
  });

  it("lastCloseOf gives the last priced bar's close, its time as ISO and the mode", () => {
    const t = [Date.UTC(2026, 11, 3) / 1000, Date.UTC(2026, 11, 4) / 1000, Date.UTC(2026, 11, 7) / 1000];
    const f = (v: number[]): Float64Array => Float64Array.from(v);
    const bars: Bars = { length: 3, time: f(t), open: f([1, 2, Number.NaN]), high: f([1, 2, Number.NaN]), low: f([1, 2, Number.NaN]), close: f([10, 11, Number.NaN]), volume: f([1, 1, Number.NaN]) };
    expect(lastCloseOf(bars, "Raw")).toEqual({ close: 11, timeUtc: "2026-12-04T00:00:00.000Z", mode: "Raw" });
    const none: Bars = { ...bars, close: f([Number.NaN, Number.NaN, Number.NaN]), open: f([Number.NaN, Number.NaN, Number.NaN]), high: f([Number.NaN, Number.NaN, Number.NaN]), low: f([Number.NaN, Number.NaN, Number.NaN]) };
    expect(lastCloseOf(none, "SplitAdjusted")).toBeNull();
  });

  it("an absent amount names the snapshot as unavailable when ref.snapshot failed", () => {
    const failed = deriveRows(GBP_PRICE, new Map(), SNAPSHOT_UNAVAILABLE);
    expect(failed.market_cap.text).toBe(MISSING);
    expect(failed.market_cap.tooltip).toContain("Shares Out missing: Snapshot unavailable");
    expect(failed.market_cap.tooltip).not.toContain("Not reported by the source");
    expect(deriveRows(GBP_PRICE, new Map()).market_cap.tooltip).toContain("Shares Out missing: Not reported by the source");
  });

  it("priceConversionText and the Stats price cell show the quote unit with its code", () => {
    expect(priceConversionText(2345, "GBp")).toBe("Price 2,345 GBp = 23.45 GBP");
    expect(priceConversionText(1234.5, "ZAc")).toBe("Price 1,234.5 ZAc = 12.345 ZAR");
    expect(priceConversionText(2345, null)).toBeNull();
    expect(priceConversionText(Number.NaN, "GBp")).toBeNull();
    expect(priceCell(GBP_PRICE, 2).text).toBe("2,345.00 GBp");
  });

  it("served rows: BYOK nulls show — with the row's source; values keep their provenance", () => {
    const byok = servedCell(snap("float_shares", null, null), "compact");
    expect(byok.text).toBe(MISSING);
    expect(byok.tooltip).toBe(BYOK);
    expect(servedCell(undefined, "pct").text).toBe(MISSING);
    const beta = servedCell(snap("beta", 1.234, null, { formula: "cov(r, r_m) / var(r_m)" }), "num2");
    expect(beta.text).toBe("1.23");
    expect(beta.tooltip).toContain("formula cov(r, r_m) / var(r_m)");
    expect(servedCell(snap("ex_div_date", null, null, { text: "2026-11-20", source: "demo" }), "text").text).toBe("2026-11-20");
    expect(servedCell(snap("insiders_pct", 4.21, "%"), "pct").text).toBe("4.21%");
    expect(servedCell(snap("insiders_pct", 0, "%"), "pct").text).toBe("0.00%");
  });
});

describe("DES EPS, ratings and intraday helpers", () => {
  const eps = (period: string, periodEnd: string, reportDate: string | null, epsMean: number | null) => ({
    figi: "F",
    period,
    periodEnd,
    reportDate,
    epsMean,
    currency: "USD",
    analysts: 10,
    source: "demo",
    knownAtUtc: KNOWN,
  });

  it("picks Q<n>, FY<yy>, FY<yy+1> and formats Mon YY", () => {
    const rows = [eps("FY2028", "2028-01-31", null, 3.1), eps("2027Q4", "2027-01-31", "2027-02-28", 0.8), eps("FY2027", "2027-01-31", "2027-03-14", 2.9)];
    const cols = pickEpsColumns(rows, "2026-12-07T15:45:01Z");
    expect(cols.map((c) => c.header)).toEqual(["Q4", "FY27", "FY28"]);
    expect(reportMonth("2027-02-28")).toBe("Feb 27");
    expect(reportMonth(null)).toBeNull();
    expect(fiscalYearEnd(1, rows)).toBe("January");
    expect(fiscalYearEnd(null, rows)).toBe("January");
  });

  it("drops periods reported before the as-of date: next quarter and next two fiscal years", () => {
    const rows = [
      eps("2026Q3", "2026-10-31", "2026-11-20", 0.7),
      eps("2026Q4", "2027-01-31", "2027-02-25", 0.8),
      eps("FY2026", "2026-01-31", "2026-02-26", 2.5),
      eps("FY2027", "2027-01-31", "2027-03-14", 2.9),
      eps("FY2028", "2028-01-31", null, 3.1),
    ];
    const cols = pickEpsColumns(rows, "2026-12-07T15:45:01Z");
    expect(cols.map((c) => c.header)).toEqual(["Q4", "FY27", "FY28"]);
    expect(cols.map((c) => c.row.period)).toEqual(["2026Q4", "FY2027", "FY2028"]);
    // A period with no report date is past once its period end is before the as-of date.
    const noReport = [eps("2026Q3", "2026-10-31", null, 0.7), eps("2026Q4", "2027-01-31", null, 0.8)];
    expect(pickEpsColumns(noReport, "2026-12-07T15:45:01Z").map((c) => c.row.period)).toEqual(["2026Q4"]);
    // A period reported on the as-of date is still the next one.
    expect(pickEpsColumns([eps("2026Q3", "2026-10-31", "2026-12-07", 0.7)], "2026-12-07T15:45:01Z").map((c) => c.row.period)).toEqual(["2026Q3"]);
  });

  it("ratings: 5 most recent, $prev → $new with raised/cut, exchange-time date", () => {
    const r = (ts: string, prev: number | null, next: number | null) => ({
      figi: "F",
      firm: "Firm A",
      analyst: null,
      rating: "Buy",
      targetPrev: prev,
      targetNew: next,
      currency: "USD",
      actionTsUtc: ts,
      source: "demo",
    });
    const rows = Array.from({ length: 9 }, (_, i) => r(`2026-11-${String(10 + i).padStart(2, "0")}T15:30:00Z`, 100, 100 + i));
    const recent = recentRatings(rows);
    expect(recent).toHaveLength(5);
    expect(recent[0]?.actionTsUtc).toBe("2026-11-18T15:30:00Z");
    expect(fmtTarget(250, "USD")).toBe("$250");
    expect(fmtTarget(41.5, "BRL")).toBe("R$ 41.50");
    expect(fmtTarget(2600, "GBp")).toBe("2,600 GBp");
    expect(fmtTarget(null, "USD")).toBe(MISSING);
    expect(targetChange(r("2026-11-01T00:00:00Z", 100, 120))).toBe("raised");
    expect(targetChange(r("2026-11-01T00:00:00Z", 120, 100))).toBe("cut");
    expect(targetChange(r("2026-11-01T00:00:00Z", null, 100))).toBeNull();
    expect(fmtActionDate("2026-12-04T15:45:00Z", "America/New_York")).toBe("12/04/26 10:45");
    expect(fmtActionDate("bad", "UTC")).toBe(MISSING);
  });

  it("lastSession keeps only the final intraday session", () => {
    const t0 = Date.UTC(2026, 11, 4, 14, 30) / 1000;
    const t1 = Date.UTC(2026, 11, 7, 14, 30) / 1000;
    const times = [t0, t0 + 60, t1, t1 + 60, t1 + 120];
    const col = (): Float64Array => Float64Array.from(times.map(() => 1));
    const bars: Bars = { length: 5, time: Float64Array.from(times), open: col(), high: col(), low: col(), close: col(), volume: col() };
    const s = lastSession(bars);
    expect(s.length).toBe(3);
    expect(s.time[0]).toBe(t1);
  });
});

describe("Snapshot CSV formula neutralisation (review round 2)", () => {
  it("railCsv neutralises provider text that starts with a formula character", async () => {
    const { railCsv } = await import("../des/index");
    const csv = railCsv([
      { label: "Exchange", value: "=cmd|' /C calc'!A0" },
      { label: "Beta", value: "0.67" },
    ]);
    expect(csv.split("\n")[1]).toBe("Exchange,'=cmd|' /C calc'!A0");
    expect(csv.split("\n")[2]).toBe("Beta,0.67");
  });
});
