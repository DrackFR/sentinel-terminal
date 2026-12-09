import { describe, expect, it } from "vitest";
import { encodeTable } from "../data/arrow";
import { decodeBarsSparse, decodeIndexSnapshot, type IndexSnapshotRow } from "../data/datasets";
import { demoBarsSparse, demoIndexSnapshot, isUnsupportedRejection, withDemoFallback } from "../data/demo";
import { WEI_CASH_INDICES } from "../data/universes/wei";
import { exchangeTime, ratioChange } from "../shared/format";
import {
  COL,
  DEFAULT_TOGGLES,
  columnsFor,
  displayRows,
  nextView,
  sourceStatement,
  tableColumns,
  viewConfig,
} from "../wei/model";
import type { DataHubClient } from "../../../registry/contracts";

const NOW = Date.parse("2026-12-08T18:00:00Z");

function row(id: string, over: Partial<IndexSnapshotRow> = {}): IndexSnapshotRow {
  return {
    instrument: id,
    source: "yahoo",
    personalUse: true,
    state: "live",
    reason: null,
    last: 6_000,
    lastMs: Date.parse("2026-12-08T17:45:00Z"),
    sessionDate: "2026-12-08",
    prevClose: 5_950,
    open: 5_960,
    dayHigh: 6_010,
    dayLow: 5_940,
    ytdBase: 5_000,
    close5d: 5_900,
    close1m: 5_800,
    close3m: 5_700,
    close1y: 4_800,
    vol30d: 0.1534,
    ma50: null,
    ma200: null,
    delayMin: 0,
    knownAtMs: NOW,
    sparkInterval: "15m",
    ...over,
  };
}

describe("WEI columns (SPEC-0021 §4.3)", () => {
  it("Standard with the default checkboxes is exactly the prototype's set; each checkbox adds or removes its column", () => {
    expect(columnsFor("standard", DEFAULT_TOGGLES)).toEqual(["Index", "2D", "Value", "Net chg", "%Chg", "Δ AVAT", "Adv/Dec", "%YTD"]);
    expect(columnsFor("standard", { ...DEFAULT_TOGGLES, index: true })).toContain("Tkr");
    expect(columnsFor("standard", { ...DEFAULT_TOGGLES, volatility: true })).toEqual(["Index", "2D", "Value", "Net chg", "%Chg", "Δ AVAT", "Adv/Dec", "Vol 30D", "%YTD"]);
    expect(columnsFor("standard", { ...DEFAULT_TOGGLES, avat: false })).not.toContain("Δ AVAT");
    expect(columnsFor("standard", { ...DEFAULT_TOGGLES, trading: false })).not.toContain("Adv/Dec");
    expect(columnsFor("standard", { ...DEFAULT_TOGGLES, futures: true })).not.toContain("Adv/Dec");
  });

  it("Session and Performance are exact; V cycles the three views", () => {
    expect(columnsFor("session", DEFAULT_TOGGLES)).toEqual(["Index", "2D", "Value", "Net chg", "%Chg", "Time", "High", "Low", "%YTD"]);
    expect(columnsFor("performance", DEFAULT_TOGGLES)).toEqual(["Index", "Value", "%Chg", "5D %", "1M %", "3M %", "%YTD", "1Y %"]);
    expect(nextView("standard")).toBe("session");
    expect(nextView("session")).toBe("performance");
    expect(nextView("performance")).toBe("standard");
  });

  it("the viewer config sorts by the hidden display order and colors only the signed columns", () => {
    const cfg = viewConfig("t", columnsFor("standard", DEFAULT_TOGGLES), 900);
    expect(cfg["sort"]).toEqual([["ord", "asc"]]);
    const cc = cfg["columns_config"] as Record<string, Record<string, unknown>>;
    expect(cc["%Chg"]?.["fg_mode"]).toBe("color");
    expect(cc["Value"]?.["fg_mode"]).toBeUndefined();
    expect(cc["Index"]?.["column_size_override"]).toBeGreaterThanOrEqual(120);
    // A wide panel caps the name column; a narrow one keeps the figures inside the host.
    const wide = viewConfig("t", columnsFor("standard", DEFAULT_TOGGLES), 1900)["columns_config"] as Record<string, Record<string, unknown>>;
    expect(wide["Index"]?.["column_size_override"]).toBe(260);
    const narrow = viewConfig("t", columnsFor("standard", DEFAULT_TOGGLES), 730)["columns_config"] as Record<string, Record<string, unknown>>;
    const total = Object.values(narrow).reduce((n, c) => n + Number(c["column_size_override"] ?? 0), 0);
    expect(total).toBeLessThanOrEqual(730 - 32);
  });
});

describe("WEI rows", () => {
  const byId = new Map(WEI_CASH_INDICES.map((ix) => [ix.id, row(ix.id)] as const));

  it("groups Americas, EMEA, APAC with counts; collapse and filter", () => {
    const rows = displayRows("", new Set(), byId);
    expect(rows.filter((r) => r.kind === "group").map((r) => r.label)).toEqual(["▾ AMERICAS 6", "▾ EMEA 8", "▾ APAC 8"]);
    expect(rows).toHaveLength(25);
    const closed = displayRows("", new Set(["EMEA"]), byId);
    expect(closed.map((r) => r.label)).toContain("▸ EMEA 8");
    expect(closed).toHaveLength(17);
    const filtered = displayRows("nikkei", new Set(), byId);
    expect(filtered.map((r) => r.label)).toEqual(["▾ APAC 1", "Nikkei 225 *"]);
    expect(displayRows("zzz", new Set(), byId)).toEqual([]);
  });

  it("a personal-use level is delayed (`*`); a row without a level is never given numbers", () => {
    const mixed = new Map(byId);
    mixed.set("idx:DAX", row("idx:DAX", { state: "unavailable", reason: "NO_SOURCE", last: null, personalUse: false, source: null }));
    const rows = displayRows("", new Set(), mixed);
    const cols = tableColumns(rows, mixed, NOW);
    const at = (label: string): number => cols["Index"]?.indexOf(label) ?? -1;
    const spx = at("S&P 500 *");
    const dax = at("DAX");
    expect(spx).toBeGreaterThan(0);
    expect(dax).toBeGreaterThan(0);
    expect(cols[COL.value]?.[spx]).toBe("6,000.00");
    expect(cols[COL.net]?.[spx]).toBe(50);
    expect(cols[COL.pct]?.[spx]).toBeCloseTo(50 / 5_950, 12);
    expect(cols[COL.ytd]?.[spx]).toBeCloseTo(0.2, 12);
    expect(cols[COL.vol]?.[spx]).toBe("15.3%");
    // Breadth and index volume need constituent data: always "—".
    expect(cols[COL.avat]?.[spx]).toBe("—");
    expect(cols[COL.advDec]?.[spx]).toBe("—");
    // 17:45Z is 12:45 in New York, today there.
    expect(cols[COL.time]?.[spx]).toBe("12:45");
    expect(cols[COL.value]?.[dax]).toBe("—");
    expect(cols[COL.net]?.[dax]).toBeNull();
    expect(cols[COL.pct]?.[dax]).toBeNull();
    // Group rows: label only.
    const grp = at("▾ EMEA 8");
    expect(cols[COL.value]?.[grp]).toBeNull();
    expect(cols[COL.avat]?.[grp]).toBeNull();
  });

  it("explains rows without a level by reason", () => {
    expect(sourceStatement([row("idx:SPX")])).toBeNull();
    const off = sourceStatement([
      row("idx:SPX", { state: "unavailable", reason: "MISSING_CREDENTIAL", last: null }),
      row("idx:DAX", { state: "unavailable", reason: "NO_SOURCE", last: null }),
    ]);
    expect(off?.lead).toBe("2 indices have no level.");
    expect(off?.rest).toContain("personal-use sources");
    expect(off?.rest).toContain("FRED key");
    expect(sourceStatement([row("idx:SPX", { state: "pending", last: null })])?.lead).toBe("Loading index levels.");
    // Personal use on: NO_SOURCE names the index that source does not carry.
    const on = sourceStatement([row("idx:SPX"), row("idx:TOPIX", { state: "unavailable", reason: "NO_SOURCE", last: null, personalUse: false, source: null })]);
    expect(on).toEqual({ lead: "1 index has no level.", rest: "The personal-use source does not carry TOPIX." });
  });

  it("exchange time is HH:MM today in the exchange zone, else MM/DD", () => {
    expect(exchangeTime(Date.parse("2026-12-08T06:30:00Z"), "Asia/Tokyo", NOW)).toBe("12/08");
    expect(exchangeTime(Date.parse("2026-12-08T17:45:00Z"), "America/New_York", NOW)).toBe("12:45");
    expect(exchangeTime(null, "America/New_York", NOW)).toBe("—");
    expect(ratioChange(110, 100)).toBeCloseTo(0.1, 12);
    expect(ratioChange(110, 0)).toBeNull();
  });
});

describe("WEI data and the DEMO adapter", () => {
  it("decodes the host's Arrow shape (timestamps, labels, nulls)", () => {
    const buf = encodeTable([
      { name: "instrument", type: "utf8", values: ["idx:SPX", "idx:DAX"] },
      { name: "source", type: "utf8", values: ["yahoo", null] },
      { name: "use_class", type: "utf8", values: ["personal_use", "official"] },
      { name: "state", type: "utf8", values: ["live", "unavailable"] },
      { name: "reason", type: "utf8", values: [null, "NO_SOURCE"] },
      { name: "last", type: "f64", values: [6_000, null] },
      { name: "last_ns", type: "ts_ns", values: [Date.parse("2026-12-08T17:45:00Z"), null] },
      { name: "known_at_ns", type: "ts_ns", values: [NOW, null] },
      { name: "delay_min", type: "u32", values: [0, null] },
      { name: "refreshing", type: "bool", values: [true, true] },
    ]);
    const snap = decodeIndexSnapshot(buf);
    expect(snap.refreshing).toBe(true);
    expect(snap.rows[0]).toMatchObject({ instrument: "idx:SPX", personalUse: true, last: 6_000, lastMs: Date.parse("2026-12-08T17:45:00Z"), delayMin: 0 });
    expect(snap.rows[1]).toMatchObject({ personalUse: false, state: "unavailable", reason: "NO_SOURCE", last: null });
    const sparse = decodeBarsSparse(
      encodeTable([
        { name: "instrument", type: "utf8", values: ["idx:SPX", "idx:SPX"] },
        { name: "ts_ns", type: "i64", values: [2_000 * 1e6, 1_000 * 1e6] },
        { name: "close", type: "f64", values: [2, 1] },
      ]),
    );
    expect(sparse.get("idx:SPX")).toEqual({ ms: [1_000, 2_000], close: [1, 2] });
  });

  it("the fixtures cover the 22 indices, live, with two sessions of 15-minute closes", () => {
    const snap = decodeIndexSnapshot(demoIndexSnapshot());
    expect(snap.rows.map((r) => r.instrument)).toEqual(WEI_CASH_INDICES.map((i) => i.id));
    expect(snap.rows.every((r) => r.state === "live" && r.last !== null && !r.personalUse)).toBe(true);
    const spx = snap.rows.find((r) => r.instrument === "idx:SPX");
    expect(spx?.last).toBe(6_912.48);
    const sparse = decodeBarsSparse(demoBarsSparse());
    expect(sparse.get("idx:SPX")?.close).toHaveLength(52);
    expect(sparse.get("idx:SPX")?.close.at(-1)).toBe(6_912.48);
    // Deterministic.
    expect(new Uint8Array(demoIndexSnapshot())).toEqual(new Uint8Array(demoIndexSnapshot()));
  });

  const hub = (query: DataHubClient["queryArrowBatch"]): DataHubClient => ({
    subscribeTopic: () => Promise.reject(new Error("no")),
    executeControlCommand: () => Promise.reject(new Error("no")),
    queryArrowBatch: query,
  });
  const req = { kind: "dataset" as const, dataset: "mkt.index_snapshot", key: "WEI.CASH", params: {}, asOfUtc: new Date(NOW).toISOString() };

  it("serves DEMO only for the mock (zero-length) or a not_ready / invalid_topic rejection", async () => {
    const mock = withDemoFallback(hub(() => Promise.resolve(new ArrayBuffer(0))));
    const fromMock = await mock.queryArrowBatch(req);
    expect(mock.mockDetected).toBe(true);
    expect(mock.isDemoBuffer(fromMock)).toBe(true);

    const notReady = withDemoFallback(hub(() => Promise.reject({ kind: "not_ready", detail: { component: "fetch_dataset_arrow" } })));
    expect(notReady.isDemoBuffer(await notReady.queryArrowBatch(req))).toBe(true);

    const real = demoIndexSnapshot();
    const live = withDemoFallback(hub(() => Promise.resolve(real)));
    const got = await live.queryArrowBatch(req);
    expect(got).toBe(real);
    expect(live.isDemoBuffer(got)).toBe(false);

    const down = withDemoFallback(hub(() => Promise.reject({ kind: "host", detail: { code: "HOST_UNAVAILABLE" } })));
    await expect(down.queryArrowBatch(req)).rejects.toMatchObject({ kind: "host" });
    expect(isUnsupportedRejection({ kind: "invalid_topic" })).toBe(true);
  });
});
