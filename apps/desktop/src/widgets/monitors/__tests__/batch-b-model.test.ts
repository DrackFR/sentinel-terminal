// Pure models of CRYP (Sentinel Crypto 10), TOP/N (deterministic severity) and CENB (SPEC-0021 A4), and
// the batch-B decoders' unit handling. Synthetic values only.
import { describe, expect, it } from "vitest";
import { encodeTable } from "../data/arrow";
import { decodeCbMetrics, decodeCryptoBars, decodeCryptoSnapshot, decodeNewsBacklog, demoDatasetB, type CryptoRow, type Series } from "../data/batch-b";
import { CRYP_DEFAULT, CRYP_INDEX10 } from "../data/universes/cryp";
import { INDEX_BASE_LEVEL, change, cryptoDigits, sentinelCrypto10, sparkValues } from "../cryp/model";
import { bankForModifier, daysTo, forecastGrid, lastDecision, localDateTime, nextBank, nextDecision, realRate, sinceDate } from "../cenb/model";
import { matchesQuery, newsTime, severityOf, tabForModifier, tickerCell, type SeverityInput } from "../news/severity";

const DAY = 86_400_000;
const at = (iso: string): number => Date.parse(iso);

const row = (instrument: string, last: number | null, openUtc: number | null): CryptoRow => ({
  instrument,
  kind: "coin",
  state: last === null ? "unavailable" : "live",
  reason: null,
  last,
  lastMs: null,
  indexPrice: last,
  markPrice: null,
  fundingRate: null,
  fundingIntervalH: null,
  funding8h: null,
  fundingApr: null,
  oiBase: null,
  oiUsd: null,
  openUtc,
  prevClose: openUtc,
  hi24h: null,
  lo24h: null,
  close24hAgo: null,
  knownAtMs: null,
});

describe("Sentinel Crypto 10", () => {
  const now = at("2026-01-04T12:00:00Z");
  // Daily closes for 2025-12-31 .. 2026-01-03 (the bar timestamp is the UTC-day open).
  const daily = new Map<string, Series>([
    ["a", { ms: [at("2025-12-31T00:00:00Z"), at("2026-01-01T00:00:00Z"), at("2026-01-02T00:00:00Z"), at("2026-01-03T00:00:00Z")], close: [100, 110, 99, 99] }],
    ["b", { ms: [at("2025-12-31T00:00:00Z"), at("2026-01-01T00:00:00Z"), at("2026-01-02T00:00:00Z"), at("2026-01-03T00:00:00Z")], close: [50, 50, 55, 55] }],
  ]);
  const rows = new Map([
    ["a", row("a", 108.9, 99)],
    ["b", row("b", 55, 55)],
  ]);

  it("chains equal-weight daily returns from 1000 and moves today versus the UTC open", () => {
    const lv = sentinelCrypto10(["a", "b"], rows, daily, now);
    // Day 1: (+10% + 0%) / 2 = +5%; day 2: (−10% + 10%) / 2 = 0%; day 3: 0%; today: (+10% + 0) / 2 = +5%.
    expect(lv?.open).toBeCloseTo(INDEX_BASE_LEVEL * 1.05, 9);
    expect(lv?.last).toBeCloseTo(INDEX_BASE_LEVEL * 1.05 * 1.05, 9);
  });

  it("is undefined when any member misses a close or a quote (members are never dropped)", () => {
    const gap = new Map(daily);
    gap.set("b", { ms: [at("2025-12-31T00:00:00Z"), at("2026-01-02T00:00:00Z"), at("2026-01-03T00:00:00Z")], close: [50, 55, 55] });
    expect(sentinelCrypto10(["a", "b"], rows, gap, now)).toBeNull();
    expect(sentinelCrypto10(["a", "b"], new Map([["a", row("a", 108.9, 99)], ["b", row("b", null, 55)]]), daily, now)).toBeNull();
    expect(sentinelCrypto10(["a", "c"], rows, daily, now)).toBeNull();
  });

  it("computes on the DEMO fixtures for all ten members", () => {
    const snap = demoDatasetB("crypto.snapshot", CRYP_DEFAULT);
    const bars = demoDatasetB("crypto.bars", CRYP_DEFAULT, { interval: "1d" });
    if (snap === null || bars === null) throw new Error("no fixture");
    const r = new Map(decodeCryptoSnapshot(snap).rows.map((x) => [x.instrument, x]));
    const lv = sentinelCrypto10(CRYP_INDEX10, r, decodeCryptoBars(bars), at("2026-12-07T15:45:01Z"));
    expect(CRYP_INDEX10).toHaveLength(10);
    expect(lv).not.toBeNull();
    expect(Number.isFinite(lv?.last)).toBe(true);
  });

  it("helpers: change, digits, sparkline window", () => {
    expect(change(110, 100)).toEqual({ net: 10, pct: 10.000000000000009 });
    expect(change(null, 100)).toEqual({ net: null, pct: null });
    expect(change(1, 0)).toEqual({ net: null, pct: null });
    expect([cryptoDigits(95_000), cryptoDigits(2.5), cryptoDigits(0.12)]).toEqual([2, 3, 5]);
    const s: Series = { ms: [at("2026-01-03T23:45:00Z"), at("2026-01-04T00:00:00Z"), at("2026-01-04T00:15:00Z")], close: [1, 2, 3] };
    expect(sparkValues(s, "1D", now)).toEqual([2, 3]);
    expect(sparkValues(s, "2D", now)).toEqual([1, 2, 3]);
  });
});

describe("news severity (deterministic)", () => {
  const item = (headline: string, extra: Partial<SeverityInput> = {}): SeverityInput => ({
    headline,
    category: "General",
    sourceClass: "Wire",
    figis: [],
    severityHint: null,
    ...extra,
  });

  it.each([
    ["Trading halt pending news in XYZ", {}, 3],
    ["Copom raises Selic rate by 50 basis points", { category: "Central banks", sourceClass: "Central bank" }, 3],
    ["FOMC holds rates steady", { category: "Central banks" }, 3],
    ["Fed chair speaks at a conference", { category: "Central banks" }, 0],
    ["Federal Reserve issues FOMC statement", { category: "Central banks", sourceClass: "Central bank" }, 3],
    ["Monetary policy decisions", { category: "Central banks", sourceClass: "Central bank" }, 3],
    ["Anything", { category: "Breaking" }, 3],
    ["Issuer discloses material fact on merger", { category: "Filings", sourceClass: "Filing" }, 3],
    ["Form 8-K Item 2.02 results of operations", {}, 3],
    ["Form 8-K Item 7.01 Regulation FD", {}, 0],
    ["Company reports quarterly results above guidance", { category: "Earnings" }, 2],
    ["Agency downgrades sovereign to BB", {}, 2],
    ["Company raises full-year guidance", {}, 2],
    ["Agencies extend comment period for proposed third-party risk management guidance", {}, 0],
    ["Consumer prices rise 0.3% in November", { category: "Macro" }, 2],
    ["Inflation chatter on social media", { category: "General" }, 0],
    ["Plant opening in Ohio", { figis: ["BBG000B9XRY4"] }, 1],
    ["Plant opening in Ohio", {}, 0],
    ["Copom statement", { severityHint: 3 }, 3],
  ] as const)("%s → %i", (headline, extra, level) => {
    expect(severityOf(item(headline, extra), new Set(["BBG000B9XRY4"]))).toBe(level);
  });

  it("modifiers, time, ticker cell and search", () => {
    expect([tabForModifier("crypto"), tabForModifier("MACRO"), tabForModifier("CB"), tabForModifier("EARNINGS"), tabForModifier(undefined)]).toEqual([
      "Crypto",
      "Macro",
      "Central banks",
      "Earnings",
      "All",
    ]);
    // Local time: today as HH:MM, other days as DD/MM.
    expect(newsTime(new Date(2026, 11, 8, 9, 5).getTime(), new Date(2026, 11, 8, 18, 0).getTime())).toBe("09:05");
    expect(newsTime(new Date(2026, 11, 7, 9, 5).getTime(), new Date(2026, 11, 8, 18, 0).getTime())).toBe("07/12");
    expect([tickerCell([]), tickerCell(["AAPL"]), tickerCell(["AAPL", "MSFT", "NVDA"])]).toEqual(["", "AAPL", "AAPL +2"]);
    expect(matchesQuery({ headline: "Copom decision", tickers: [], source: "BCB" }, "copom")).toBe(true);
    expect(matchesQuery({ headline: "Copom decision", tickers: ["PETR4"], source: "BCB" }, "petr")).toBe(true);
    expect(matchesQuery({ headline: "Copom decision", tickers: [], source: "BCB" }, "fomc")).toBe(false);
  });
});

describe("CENB model", () => {
  const decisions = [
    { date: "2026-09-17", rate: 14.5, changeBp: 0, lower: null, upper: null, deposit: null, lending: null, vote: null },
    { date: "2026-10-29", rate: 14.25, changeBp: -25, lower: null, upper: null, deposit: null, lending: null, vote: null },
    { date: "2026-12-09", rate: 14.25, changeBp: 0, lower: null, upper: null, deposit: null, lending: null, vote: null },
  ];
  it("last decision, since date, next decision and days to go", () => {
    expect(lastDecision(decisions)?.date).toBe("2026-12-09");
    expect(sinceDate(decisions)).toBe("2026-10-29");
    const now = at("2026-12-09T12:00:00Z");
    const events = [
      { atMs: now - DAY, iso: "", kind: "decision", title: "past", status: "done" },
      { atMs: now + 3 * DAY, iso: "", kind: "statement", title: "statement", status: "scheduled" },
      { atMs: now + 40 * DAY, iso: "", kind: "decision", title: "next", status: "scheduled" },
    ];
    expect(nextDecision(events, now)?.title).toBe("next");
    expect(daysTo(now + 40 * DAY, now)).toBe(40);
    expect(daysTo(now - DAY, now)).toBe(0);
  });

  it("bank selection and cycling", () => {
    expect([bankForModifier("fed"), bankForModifier("ECB"), bankForModifier("xyz"), bankForModifier(undefined)]).toEqual(["FED", "ECB", "BCB", "BCB"]);
    expect([nextBank("BCB"), nextBank("FED"), nextBank("ECB")]).toEqual(["FED", "ECB", "BCB"]);
  });

  it("local decision time in the bank's zone", () => {
    // 2026-12-09 21:30 UTC = 18:30 in São Paulo (UTC−3, no DST since 2019).
    const t = localDateTime(at("2026-12-09T21:30:00Z"), "America/Sao_Paulo");
    expect(t.date).toBe("2026-12-09");
    expect(t.time.startsWith("18:30")).toBe(true);
  });

  it("real rate needs both inputs", () => {
    const m = (key: string, value: number | null) => ({ key, label: key, value, unit: "%", date: null, source: null, reason: null, knownAtMs: null });
    expect(realRate([m("policy_rate", 14.25), m("cpi_yoy", 4.25)])).toBe(10);
    expect(realRate([m("policy_rate", 14.25), m("cpi_yoy", null)])).toBeNull();
  });

  it("forecast grid Y−4…Y+2 with `e` headers on projected columns", () => {
    const g = forecastGrid(
      [
        { row: "cpi", year: 2025, value: 5.1, projection: false, source: "x" },
        { row: "cpi", year: 2027, value: 3.9, projection: true, source: "x" },
      ],
      at("2026-12-09T00:00:00Z"),
    );
    expect(g.years).toEqual([2022, 2023, 2024, 2025, 2026, 2027, 2028]);
    expect(g.headers).toEqual(["2022", "2023", "2024", "2025", "2026", "2027e", "2028"]);
    expect(g.rows.find((r) => r.id === "cpi")?.cells.map((c) => c.value)).toEqual([null, null, null, 5.1, null, 3.9, null]);
  });
});

describe("batch-B decoders", () => {
  it("Timestamp columns decode to epoch ms; i64 ns columns are converted", () => {
    const ms = at("2026-12-08T18:00:00Z");
    const metrics = decodeCbMetrics(
      encodeTable([
        { name: "key", type: "utf8", values: ["policy_rate"] },
        { name: "value", type: "f64", values: [14.25] },
        { name: "known_at_ns", type: "ts_ns", values: [ms] },
      ]),
    );
    expect(metrics.metrics[0]?.knownAtMs).toBe(ms);
    const news = decodeNewsBacklog(
      encodeTable([
        { name: "id", type: "utf8", values: ["x"] },
        { name: "headline", type: "utf8", values: ["h"] },
        { name: "published_ns", type: "i64", values: [ms * 1e6] },
        { name: "tickers", type: "utf8", values: ["A,B"] },
      ]),
    );
    expect(news[0]?.publishedMs).toBe(ms);
    expect(news[0]?.tickers).toEqual(["A", "B"]);
  });
});
